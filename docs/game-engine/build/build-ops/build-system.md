# Build system build spec (`euc_build`, `xtask`)

| | |
|---|---|
| Module spec | [build-ops/build-system.md](../../modules/build-ops/build-system.md) |
| Crates | `euc_build` (L6), `xtask` (outside the layers) |
| Level now | v1 partial: workspace, `check-deps`, `check-settings`, `check-plan`, `xtask ci`, `deny.toml` |
| Next level | crate sides, the server check and determinism lints (M0), layer map as data, edition 2024, profiles and the CI graph (M1), hot builds (P3a), shared cache and remote execution (P4) |
| Checked against | `main` at `7ae8947` |

## Where the code stands

- `euc_build`: `required_checks()` and `policy_files()` name the checks; `ci.rs` holds
  `CiPipeline`, `CiStep`, `run_pipeline`, `CiReport`, `CiSettings` and the affected-crate selector
  (BUILD-08, done); `profile.rs` loads `engine/ci/profiles.ron`, checks the shipping rules and
  turns a profile into a Cargo invocation (BUILD-07, done). It runs nothing itself: `xtask ci`
  and `xtask build` exec Cargo.
- `xtask` (945 lines): `check-deps` against the layer map in `engine/layers.ron`, read through
  `euc_agents::LayerMap` as agent orchestration's plan validator reads it (normal
  every dependency form but dev, from `cargo metadata`; BUILD-05, done; the file is a protected area for the architect), `check-settings`, `check-plan` and `plan` (this folder's checker), `ci`
  (the steps of `engine/ci/pre-merge.ron`, `--affected`, a report in `target/ci/report.json`),
  `package`, `repro`, `budgets-sync`, `build --profile` (BUILD-07, done; a shipping server
  build refuses a client or tool crate in its closure; `--time` writes clean and incremental times
  to `target/build-times/` for the baseline a person commits), `hot-build`, `check-hot-reload`,
  `codegen` and `schema` (BUILD-09, review: `euc_build::hot` and `euc_build::codegen` hold the
  logic; the codegen tools themselves are not built yet, so `codegen` names each missing one).
- `.github/workflows/engine.yml` runs the same steps, but the repository's Actions minutes are used
  up, so `cargo run -p xtask -- ci` on a person's or agent's machine is the gate for now.
- The workspace is on edition 2024 (BUILD-06, done). `rustfmt.toml` keeps the 2021 format
  style; the `collapsible_if` sites are let chains now and clippy denies every warning in the
  pre-merge pipeline, `gate.clippy` and the workflow alike. No engine library code or test
  writes the process environment; `euc_platform::env::set_startup_var` is an `unsafe fn` for a
  program's `main` before any thread starts.
- Nothing checks that sim and server crates stay free of window, GPU and audio code (README §7.1
  rule 5). `euc_platform` pulls `winit` and `gilrs` into every crate above it (PLAT-01 fixes the
  crate; BUILD-02 adds the check).
- Clock reads and hash containers in sim crates (counted on `7ae8947`): `euc_ecs` 5 clock reads
  and 9 hash-container uses, `euc_nav` 1 and 10, `euc_nav_build` 0 and 2, `euc_script` 3 and 0,
  `euc_reflect` 0 and 5, `euc_gameplay` 0 and 1. The kernel, platform, diagnostics, transport and
  audio read the clock by design.
- **Missing:** the editor, console and cook-worker profiles, the committed build-time baseline,
  the codegen tools (schema, cvars, bindgen) and `check-hot-reload` in the pre-merge pipeline, the forge hook, a cache shared across machines (BUILD-35), remote execution. Settings: 8 keys,
  7 live (`build.jobs`, `build.sccache`, `build.affected_tests`, `build.pre_merge_timeout_min`,
  and BUILD-10's `build.snapshot_keep`, `build.snapshot_max_gib`, `build.sccache_max_gib`).

## Work packages

### BUILD-01 Crate sides in Cargo metadata

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| M0 | S | — | done |

**Goal.** Every workspace crate says which side it belongs to and whether it ships, so checks can
reason about server builds without a hand-kept list.

**Read first.** README §7.1 rule 5; the direction review's R3 row; `engine/xtask/src/layers.rs`
(`euc_manifests`, `package_name`).

**Change.** Each `engine/crates/**/Cargo.toml` and `engine/games/*/Cargo.toml` gets

```toml
[package.metadata.euc]
side = "shared"   # shared | server | client | tool
ships = true      # false for editor, tooling, verification and xtask-only crates
```

`shared` means it may be linked by a dedicated server (sim, gameplay, networking, assets at
runtime); `client` means presentation (RHI, renderer, audio device, UI, client); `tool` means the
studio, cook, MCP, verification and build crates. A new `xtask` module `sides.rs` reads them and
`check-deps` fails a crate with no `side`, an unknown value, or a `shared`/`server` crate that
depends on a `client` or `tool` crate.

**Tests.** `xtask` unit tests on fixture manifests: missing side, bad value, shared → client edge
rejected, client → shared accepted.

**Done when.** `cargo test -p xtask`; `cargo run -p xtask -- check-deps`; `cargo run -p xtask -- ci`.

**Review.** Sides follow the module specs' crate lists; where a crate's side is unclear (for example
`euc_input`, which has both a sim part and a device part), the PR lists it with the reason chosen.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-20): `reviews/done-sweep/batch1-ruling-b.md` B4, with the architect's sign-off (delegated) for `euc_memory/Cargo.toml` and `euc_rhi/Cargo.toml`; record `reviews/done-sweep/BUILD-01.md`, on `main` a22556d5 (`ci-logs/done-sweep/main-ci-a22556d5-r2.log`, "ci ok"). Every dependency is `done`.

### BUILD-02 `xtask check-server`

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| M0 | M | BUILD-01, PLAT-01 | done |

**Goal.** One command proves no `shared` or `server` crate pulls `winit`, `wgpu`, `cpal`, `gilrs`,
`egui` or a `client` crate into its normal dependency closure, and `xtask ci` runs it.

**Read first.** BUILD-01; PLAT-01's **Done when**; `cargo metadata --format-version 1` (the `resolve`
graph and `dep_kinds`).

**Change.** `engine/xtask/src/server.rs`: run `cargo metadata` once, walk each `shared`/`server`
crate's normal dependencies (skip dev and build edges, honour the features each edge enables), and
report the path from the crate to each forbidden package. Add `check-server` to the usage text and
to `ci()` after the layer check. The forbidden list lives in one constant with a comment naming
README §7.1 rule 5.

**Tests.** A fixture `cargo metadata` JSON (written by the test) with a shared → winit path reports
the full path; a clean fixture passes.

**Done when.** `cargo run -p xtask -- check-server` passes on the workspace (after PLAT-01, since every
offending path known on `7ae8947` runs through `euc_platform`'s `winit` and `gilrs`); `cargo test -p xtask`; `cargo run -p xtask -- ci`.

**Review.** No allow list of known violations; if a crate still fails, the fix belongs in that crate
or this WP waits.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-20): `reviews/done-sweep/batch8-ruling-a.md` A2, with the architect's sign-off (delegated) for its layer-map change; record `reviews/done-sweep/BUILD-02.md`, on `main` c50f3058 (`ci-logs/netc25-pr2/netc25-pr2-ci-893ad8d3.log`, PR #509's head 893ad8d3, engine tree 06c255b8 equal to main's, "ci ok"). Every dependency is `done`.

### BUILD-03 Refresh the docs that describe removed games as present

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| M1 | M | — | done |

**Goal.** No doc says the removed P1 or P2 game is in the repository, playable, gated or waiting on
a task, while history (what those phases proved, decision logs) stays.

**Read first.** AGENTS.md (the games were removed in October 2026); `HANDOFF.md`;
`docs/game-engine/progress.md`.

**Steps.**
1. Grep `docs/` and `engine/crates` for the removed games' titles and `task 20[0-9]`.
2. Sort each hit into *history* (keep) or *present-tense claim* (rewrite). Known claims: the roadmap
   README saying the P2 game is playable; the Implementation status of navigation, asset database
   (task 202) and verification (bot and screenshot gates, task 201 goldens); module definitions of
   done that name the P1 game as the game that proves them (reword to "the phase game", keeping the
   targets).
3. Rewrite claims to match the code, and list every changed line in the PR.

**Tests.** None (docs). `cargo run -p xtask -- check-settings` still passes (it reads READMEs).

**Done when.** The grep in step 1 shows only history; `cargo run -p xtask -- ci`.

**Review.** No Open section marked Decided; no `docs/game/` file touched; roadmap phase plans keep
their content.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-21): `reviews/done-sweep/batch15-ruling-b.md` B5, with the qa-lead sign-off (delegated) for `.github/workflows/engine.yml`; its Done when's grep is `ci-logs/done-sweep/extra-b15.log`:2 to :4 and the title grep run in B5, with titles taken from the folders deleted under `engine/games/`; BUILD-26 filed; record `reviews/done-sweep/BUILD-03.md`, on `main` cd2c9ecc (`ci-logs/done-sweep/main-ci-cd2c9ecc.log`, "ci ok", no skips; the code was read at cd2c9ecc). Every dependency is `done`.

### BUILD-04 Determinism lints

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| M0 | M | BUILD-01, NAV-01 | done |

**Goal.** Clippy fails a `shared` crate that reads the wall clock, uses an unseeded RNG or uses a
`HashMap`/`HashSet` with the default hasher, so README rule 7 is checked instead of remembered.

**Read first.** [Rules for every work package](../README.md#rules-for-every-work-package) rule 7;
"Where the code stands" above for the current counts; NAV-01.

**Change.**
- `engine/clippy.toml`: `disallowed-methods` for `std::time::Instant::now`,
  `std::time::SystemTime::now` and `rand::thread_rng`; `disallowed-types` for
  `std::collections::HashMap`, `std::collections::HashSet` and
  `std::collections::hash_map::RandomState`, each with a `reason`.
- Crates whose side is `client` or `tool`, and the kernel, platform, diagnostics, transport and
  audio (which own real time), add `#![allow(clippy::disallowed_methods, clippy::disallowed_types)]`
  at the crate root with a comment saying why.
- In the remaining shared crates, replace each use: clock reads go through `euc_kernel` time or a
  diagnostics scope (`euc_script`'s `host.rs`, `euc_ecs` `lib.rs`); hash containers become
  `BTreeMap`/`BTreeSet` where iterated, or keep a fixed hasher with a local `#[allow]` and a reason
  where only looked up. Tests may allow the lint in their own module.
- `engine/Cargo.toml` gains `[workspace.lints.clippy]` with `disallowed_methods = "deny"` and
  `disallowed_types = "deny"`, and every crate sets `lints.workspace = true`, so the lints fail even
  without `-D warnings`. A crate-root `#![allow]` still overrides them where allowed above.

**Tests.** The existing tests pass unchanged; a fixture crate under `engine/xtask/tests/` that calls
`Instant::now` fails clippy.

**Built.** Each crate sets its own `[lints.clippy]` in place of `[workspace.lints.clippy]` and
`lints.workspace = true`: Cargo refuses a crate-level `[lints]` table beside `lints.workspace`, and
each crate keeps its own `unsafe_code` level. Shared crates deny both lints; a crate with no
section gets clippy's default, warn, which every clippy step's `-D warnings` fails. Accepted by
the delegate (`reviews/done-sweep/batch8-ruling-a.md` A1); the gaps are BUILD-22.

**Done when.** `cargo clippy --workspace --all-targets -- -D warnings`; `cargo test`;
`cargo run -p xtask -- ci`.

**Review.** Every `#[allow]` has a reason; no behaviour change in sim crates beyond iteration order
(state hashes from ECS-01 unchanged or explained).

**Done.** Marked done by delegated review (Decision Maker, 2026-11-20): `reviews/done-sweep/batch8-ruling-a.md` A1, with BUILD-22 filed, a Built line recording per-crate `[lints.clippy]`, the architect's sign-off (delegated) for the `euc_memory` and `euc_rhi` lint lines and the qa-lead's for the lints as a gate; record `reviews/done-sweep/BUILD-04.md`, on `main` c50f3058 (`ci-logs/netc25-pr2/netc25-pr2-ci-893ad8d3.log`, PR #509's head 893ad8d3, engine tree 06c255b8 equal to main's, "ci ok"). Every dependency is `done`.

### BUILD-05 Layer map as data

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| M1 | S | BUILD-01 | done |

**Goal.** `LAYERS` and `PEERS` move from `layers.rs` to `engine/layers.ron`, read by `xtask`,
`euc_knowledge` and agent orchestration's plan validator, so the map has one source.

**Tests.** `xtask` layer tests read the RON; a round-trip test proves the RON equals the old table.

**Done when.** `cargo test -p xtask -p euc_knowledge`; `cargo run -p xtask -- check-deps`;
`cargo run -p xtask -- ci`.

**Review.** `engine/layers.ron` is added to `agents/protected-areas.ron` in the same PR, marked for a
person's approval.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-21): `reviews/done-sweep/batch15-ruling-b.md` B2, with the architect sign-off (delegated) for `engine/layers.ron` and `engine/xtask/src/layers.rs` (`reviews/m0-m1-protected-review.md` verdict 2); BUILD-25 filed; record `reviews/done-sweep/BUILD-05.md`, on `main` cd2c9ecc (`ci-logs/done-sweep/main-ci-cd2c9ecc.log`, "ci ok", no skips; the code was read at cd2c9ecc). Every dependency is `done`.

### BUILD-06 Edition 2024

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| M1 | L | BUILD-04 | done |

**Goal.** The workspace builds on edition 2024 with no behaviour change.

**Steps.** `cargo fix --edition` crate by crate in layer order, one commit per group; fix
`unsafe extern`, `gen` keyword, RPIT capture and `if let` scope changes by hand; set
`edition = "2024"` in `[workspace.package]`.

**Done when.** `cargo test`; `cargo run -p xtask -- ci`.

**Review.** No public API change; tail-expression drop order changes reviewed in `unsafe` and lock
code.

- **Fixed in the done sweep** (`reviews/done-sweep/batch15-ruling-b.md` B3.1):
  `euc_platform::env::set_startup_var` was a safe `pub fn` around `std::env::set_var`, called
  from library code (`euc_rhi`'s lavapipe fallback, after the Vulkan loader had started and on
  any thread) and from two tests, which got around `euc_rhi`'s `deny(unsafe_code)` and
  `euc_verify_harness`'s `forbid`. It is a `pub unsafe fn` now, with a `# Safety` section, and
  nothing in the engine calls it:
  - `euc_rhi` no longer writes `VK_DRIVER_FILES`. `Instance::new` makes one instance; the
    Vulkan loader finds an installed lavapipe like any other driver (checked in a cloud
    container with no GPU: `llvmpipe` is listed), and `CONTRIBUTING.md` says to set the
    variable in the shell on a host where it does not. `euc_rhi` keeps its one allowed
    `unsafe` site.
  - `euc_client::content_source_from` takes the environment as a lookup, and
    `euc_verify_harness::run_test_logged` takes the log path, so the two tests pass the
    values in; `euc_verify_harness` drops its `euc_platform` dev-dependency.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-21): `reviews/done-sweep/batch15-ruling-b.md` B3 and its addendum for PR #554 (B-P1 to B-P5), with the architect sign-off (delegated) for `euc_rhi/src/device.rs`; the B-P3 adapter evidence is `ci-logs/b15-gpu-adapter-547bb648.log` (llvmpipe found with no `VK_*` variable); merged in #554 as 459fcad3; record `reviews/done-sweep/BUILD-06.md`, on `main` 459fcad3 (`ci-logs/done-sweep/main-ci-459fcad3.log`, "ci ok", no skips; the fix was read at 1d52936c). Every dependency is `done`.

### BUILD-07 Build profiles and a build-time baseline

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| M1 | M | BUILD-01 | done |

**Goal.** `client-ship` and `server-ship` profiles exist as RON, `xtask build --profile <name>` turns
one into a Cargo invocation, and a baseline records clean and incremental build times on the
reference machine.

**Read first.** Module spec Profiles and task slicing step 3.

**Change.** `euc_build/src/profile.rs` (load, check shipping rules: never `editor` or `tools`;
`server-ship` never links a `client` crate), `xtask build`. Optional sccache when `build.sccache` is
on and `sccache` is on `PATH`.

**Tests.** Golden Cargo argument lists per profile; `server_ship_with_client_crate_refused`.

**Settings.** `build.jobs`, `build.sccache` live.

**Done when.** `cargo test -p euc_build -p xtask`; `cargo run -p xtask -- check-settings`;
`cargo run -p xtask -- ci`.

**Review.** The build-time numbers go in `verify/baselines/` as a separate commit for a person to
approve.

Still open:
- Carried to VER-20 (delegated review, Decision Maker, 2026-11-20): the build-time baseline on the reference machine. Run
  `cargo run -p xtask -- build --profile client-ship --time` and the same with `server-ship`. The
  clean and incremental wall times from `target/build-times/<profile>.json` go into
  `verify/baselines/` in a commit of their own, which a person approves (`qa-lead` owns that
  protected area). No build-time baseline is committed yet.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-20): `reviews/done-sweep/batch4-ruling-b.md` B2, with the qa-lead's sign-off (delegated) for `engine/ci/profiles.ron` as created in faac9ca8 (not TELE-06's later edit), and the build-time Person check carried to VER-20; record `reviews/done-sweep/BUILD-07.md`, on `main` a22556d5 (`ci-logs/done-sweep/main-ci-a22556d5-r2.log`, "ci ok"). Every dependency is `done`.

### BUILD-08 CI graph as data and `CiReport`

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| M1 | M | — | done |

**Goal.** `xtask ci` reads its steps from `engine/ci/pre-merge.ron` and writes a `CiReport` JSON, and
`xtask ci --affected` runs tests only for crates a change reaches.

**Read first.** Module spec task slicing step 5; `euc_verify`'s suite selection (reuse it by
execing `euc-verify`, not by depending on it: invariant 4).

**API.** `pub enum CiStep { Cargo(Vec<String>), Xtask(Vec<String>), Verify(Vec<String>), Package }`;
`pub struct CiReport { pub steps: Vec<CiStepResult>, pub ok: bool }`.

**Tests.** A fixture pipeline with a failing step stops the run and records it.

**Settings.** `build.affected_tests`, `build.pre_merge_timeout_min` live.

**Done when.** `cargo test -p euc_build -p xtask`; `cargo run -p xtask -- ci` gives the same steps as
before; `cargo run -p xtask -- check-settings`.

**Review.** The GitHub workflow calls `xtask ci` rather than repeating its steps.

**Fix (done-sweep finding B1, `reviews/done-sweep/batch2-ruling-b.md`; review).** `affected.rs` read a
dependency's rename as the first quoted string after the text `package` anywhere on the line, so
`euc_package = { workspace = true, features = ["tools"] }` became `tools` and `ci --affected`
skipped `euc_engine_mcp` when `euc_package` changed; it also missed dotted keys and
`[dependencies.x]` tables. It now reads dependencies through `xtask/src/manifest.rs`, one parser
shared with the side check (BUILD-21), which reads `package = "…"` only as a key of the
dependency's inline table, dotted key or own table. Tests: fixtures for `features = [..]` on a
name containing "package", a dotted key and the table form
(`features_on_a_name_containing_package_are_not_a_rename`, `dotted_keys_name_the_dependency_once`,
`a_dependency_can_be_a_table_of_its_own`); `the_workspace_manifests_read_as_cargo_reads_them`
compares the parser with `cargo metadata` for every workspace manifest; and
`a_change_to_euc_package_reaches_the_crates_that_use_it`. Plain `ci`, the merge gate, was never
affected.

Still open:
- Signed off (delegated, qa-lead): `engine/ci/pre-merge.ron` as created in 865d76bc, which lists
  the old hard-coded steps in the old order and weakens no gate.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-20): `reviews/sweep-fixes-pr527-review.md` W4 to W6 ("Per WP after the merge"), which closes `reviews/done-sweep/batch2-ruling-b.md` B1, with the qa-lead sign-off (delegated) for `engine/xtask/src/{manifest,affected,sides,main}.rs` and 865d76bc's for `pre-merge.ron` standing; record `reviews/done-sweep/BUILD-08.md`; merged in #527 (82bd446b), with its logs `ci-logs/sweep-fixes-ci-62cda49.log`, `ci-logs/sweep-fixes-debug-on-62cda49.log`, `ci-logs/sweep-fixes-rhi-extra-62cda49.log`, `ci-logs/sweep-fixes-targeted-0769299.log`, `ci-logs/sweep-fixes-targeted-73324c8.log`, `ci-logs/sweep-fixes-build08-build21-mutations.log`, each "ci ok" with no skips where it is a full run. Every dependency is `done`.

### BUILD-09 Hot builds and codegen hooks

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | M | BUILD-08, SCRIPT-01 | done |

**Scope.** The hot-build driver for scripting's plugin crates, `check-hot-reload` lints, codegen
stubs that exec missing tools with a clear error.

**Spec.** Task slicing step 6.

**Done when** (added at marking by delegated review, Decision Maker, 2026-11-22). `cargo test -p euc_build -p xtask`; `cargo run -p xtask -- ci`.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-22): `reviews/done-sweep/batch18-ruling-a.md` A7, with the Done when line added; record `reviews/done-sweep/BUILD-09.md`, on `main` 7545d490 (`ci-logs/done-sweep/main-ci-7545d490.log`, "ci ok", no skips; the code was read at 7545d490; main 193fd1d4 adds only #560 (`euc_lighting`) and #562 (a test), neither in its crates). Every dependency is `done`.

### BUILD-10 Shared cache and warm snapshots

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | L | BUILD-07 | done |

**Goal.** A new worktree, a fresh container or a `rm -rf target` before the gate starts from a
warm target instead of compiling every third-party crate again, and a machine with sccache shares
compiled crates between its checkouts. Both are opt-in, both are local to one machine, and neither
can give a stale build: when anything that changes build outputs differs, the result is a cache
miss. The remote half (a cache shared across machines, for agents on many hosts and cook workers)
is BUILD-35.

**Read first.** Module spec: What to build items 6 and 15, "Cache key", "Data formats" (cache
config, warm snapshot), task slicing step 8, Evolution path v2, BUILD-D5. `docs/agents.md` ("Several
agents at once": one target directory per checkout, NETC-27) and `xtask/src/target_guard.rs`;
`CONTRIBUTING.md` (the gate, `CARGO_INCREMENTAL=0`, debug info off); `euc_build::profile`
(`BuildSettings`, `BuildHost::sccache_installed`, BUILD-07); `euc_compress` (the one zstd wrapper).
Cargo's freshness rules: a unit is fresh when its fingerprint hash matches and its dep-info is
newer than every input it lists; a third-party unit's inputs are fixed by the lock, a path
(workspace) unit's are the checkout's files, and a path unit's hash is the same in every checkout
of the workspace, which is why NETC-27 happened.

**Change.** New `engine/xtask/src/cache.rs` (the key, the archive, snapshot, restore, prune,
status, the sccache report) and `engine/xtask/src/cache/` for its parts if it grows; the `cache`
subcommand in `xtask/src/main.rs`; three settings in `euc_build::BuildSettings`
(`crates/build-ops/euc_build/src/profile.rs`) and `build-system.settings.ron`; xtask depends on
`euc_compress` and `blake3` (both already in the workspace, no new third-party crate). Docs:
`CONTRIBUTING.md`, `docs/agents.md`, the module spec's Implementation status, `progress.md`.

**Design.**

- *Where.* One cache folder per machine: `EUC_CACHE_DIR`, else `$XDG_CACHE_HOME/eucalyptus`, else
  `~/.cache/eucalyptus` (`%LOCALAPPDATA%\eucalyptus` on Windows). Snapshots live in
  `<cache>/snapshots/<key>/`, sccache's local cache in `<cache>/sccache`. A machine path, so an
  environment variable, not a setting; nothing in it is a secret.
- *Key.* blake3 over a canonical text of everything that changes every output at once: the
  snapshot format version, `Cargo.lock`, `rustc -vV` (version, commit, host triple), `cargo -V`,
  `rust-toolchain.toml`, every `.cargo/config.toml` Cargo reads for the workspace (the workspace's,
  its parents', `CARGO_HOME`'s), `CARGO_HOME` itself, and the environment that changes outputs
  (`RUSTFLAGS`, `CARGO_ENCODED_RUSTFLAGS`, `RUSTDOCFLAGS`, `CARGO_INCREMENTAL`, `CARGO_BUILD_*`,
  every `CARGO_PROFILE_*`, `CARGO_TARGET_*`, `CC`, `CXX`, `CFLAGS`, `CXXFLAGS`, `LDFLAGS`, `AR`,
  `PKG_CONFIG_PATH`, `CMAKE_*`, `SDKROOT`, `MACOSX_DEPLOYMENT_TARGET`). Profiles, features and
  target triples need no key of their own: a snapshot holds the whole target folder, and Cargo
  keeps every profile, feature set and triple in a unit of its own, hashed by them. The key text
  is kept beside the snapshot, so a miss names the lines that differ from the nearest snapshot.
  `RUSTC_WRAPPER` is not in the key: sccache returns the bytes rustc wrote.
- *What a snapshot holds.* The target folder without what is not build state: `tmp`, `ci`,
  `ci-debug`, `hot`, `build-times`, `package`, `doc`, `incremental` folders, the checkout marker
  (`.euc-checkout`) and Cargo's lock files. Each file is stored as zstd frames of at most 128 KiB
  (the largest window `euc_compress` decodes) in a few pack files, with an index of path, mode,
  modification time, size and blake3. Restore checks every file's hash.
- *Workspace crates.* Third-party units are safe to reuse whenever the key matches: the lock
  fixes their sources by checksum or commit. A workspace unit is judged by file times, and its
  test binaries carry the checkout's absolute paths (`CARGO_MANIFEST_DIR`), so the index marks
  each file that belongs to a workspace unit (by the unit hash in its `.fingerprint/<package>-<hash>`
  folder) and whether that unit is *current*: Cargo's own rule at snapshot time, every input it
  lists (dep-info, `rerun-if-changed`) older than the unit's start, and every input a file of the
  source tree or under the target, `CARGO_HOME` or the sysroot.
  Restore keeps workspace units only when the checkout is at the same absolute path and its
  source tree (every tracked and untracked, not ignored file, by content) hashes the same as at
  snapshot time; it then keeps the current ones and gives them the restore time, so Cargo sees
  them newer than the sources it was built from. Otherwise it leaves every workspace unit out and
  Cargo builds them. A wrong guess is always a rebuild, never a stale crate.
- *Safety with several worktrees.* Snapshot writes into `<cache>/snapshots/.tmp-*` and renames into
  place; restore writes a sibling `.target-restore-*` beside the target folder and renames it to
  the target, so a reader never sees half a folder and two restores cannot both win. A restore
  holds a shared lock on the snapshot (`std::fs::File::lock_shared`); prune and a replacing
  snapshot take it exclusively and skip a snapshot in use. Restore refuses a target folder that
  exists and is not empty (`--replace` moves it aside first), then writes the checkout marker, so
  `xtask ci`'s NETC-27 guard accepts it. Snapshot refuses a target folder another checkout marked.
- *Disk.* `build.snapshot_keep` snapshots at most and `build.snapshot_max_gib` in total, the most
  recently used kept; `snapshot` prunes after writing, and `prune` runs it alone. A snapshot that
  would not fit alone is refused before it is written.
- *sccache.* A separate binary, never a dependency, never needed by `xtask ci`. `xtask cache env`
  prints the lines that turn it on for a shell (`RUSTC_WRAPPER`, `SCCACHE_DIR` in the cache
  folder, `SCCACHE_CACHE_SIZE` from `build.sccache_max_gib`), or says it is not installed and how
  to install it. `status` reports it and its stats. `xtask build` and `hot-build` keep using it
  when `build.sccache` is on, as before. Cargo itself has no stable shared cache for several
  checkouts (a shared `CARGO_TARGET_DIR` is NETC-27), so sccache is the shared compile cache.

**API.** `cargo run -p xtask -- cache <command>`:

```text
cache snapshot [--target-dir <dir>]           save the target folder under the current key
cache restore  [--target-dir <dir>] [--replace]  restore the snapshot for the current key
cache prune    [--keep N] [--max-gib N]       apply the retention limits now
cache status                                  key, snapshots, hit or miss, sccache
cache env                                     shell lines that turn sccache on
```

A miss is not an error: `restore` prints `cache miss` and the differing key lines and exits 0,
so a script runs `restore` then the build. `--require` makes a miss exit 3.

**Steps.**
1. The key text and hash, the cache folder, the source-tree hash.
2. The archive: pack writer and reader on `euc_compress`, the index, hash checks, in threads.
3. Snapshot: classify workspace units, write to a temporary folder, rename, prune.
4. Restore: lock, unpack into a sibling, drop or keep workspace units, set times, rename, marker.
5. Prune, status and env; the settings; docs.
6. Prove it here: a crate's tests from clean and from a restored snapshot (same path, other
   worktree, other source tree), with the times and the disk used recorded below.

**Tests.** xtask unit tests on scratch folders (no Cargo run): the key changes with each input
and not with `RUSTC_WRAPPER`; an archive round-trips files, modes and times and refuses a
corrupted pack; restore into an existing target is refused and `--replace` works; a second restore
racing the first loses cleanly; workspace units are dropped for another root or another tree and
kept with the restore time for the same tree, and a non-current unit is dropped; prune keeps the
newest within both limits and skips a locked snapshot; a snapshot of a target marked by another
checkout is refused. Against real Cargo builds of a fixture workspace (one member, `app`, using
`gitdep` from a local git repository, which Cargo judges as it judges a crates.io crate), with
its own `CARGO_HOME`: the same folder and tree restores everything and Cargo compiles nothing; an
edited source leaves `app` out, Cargo compiles it and the binary prints the edit, while `gitdep`
stays fresh; a copy of the checkout in another folder rebuilds `app` and keeps `gitdep`; a source
touched after the build makes no unit current; two restores into one target folder do not both
win and leave nothing behind.

**Settings.** `build.snapshot_keep` (Int 1 to 64, default 3), `build.snapshot_max_gib` (Int 1 to
4096, default 20), `build.sccache_max_gib` (Int 1 to 4096, default 10), each `live: true`.

**Done when.** `cargo test -p xtask -p euc_build`; `cargo run -p xtask -- check-settings`;
`check-plan`; the proof run recorded below; `cargo run -p xtask -- ci` from a clean target.

**Review.** No path to a stale build: every input that changes outputs is in the key or judged by
Cargo, and workspace units are kept only on an identical tree at the same path. Restore is atomic
and safe beside other worktrees. Disk stays within the settings. `xtask ci` and its results are
unchanged, with or without sccache.

**Built (review).** `xtask cache snapshot|restore|prune|status|env` in `xtask/src/cache.rs`
(`cache/key.rs`, `cache/archive.rs`, `cache/tests.rs`); `BuildSettings` reads the three new
settings; CONTRIBUTING ("Warm builds"), `docs/agents.md` ("Start warm, not clean"). The remote
half is BUILD-35. The `eucalyptus` MCP server did not connect, so the board was not updated (delegated, Decision Maker, 2026-12-02: moot: the marking records the status).

Provisional on: none (BUILD-07 is done).

Choices, and why:
- *No new third-party crate.* Packs go through `euc_compress` (the one zstd wrapper; `zstd` is
  decided) and the key through `blake3`, both already workspace dependencies. A tar crate or the
  `tar`/`zstd` programs would be a new dependency or not portable to Windows.
- *Frames of 128 KiB.* `euc_compress` decodes no window above 128 KiB; level 3. The engine's test
  target shrinks about 3.6 times (0.53 GiB to 0.14 GiB for xtask's tests; the full gate below).
- *XXH64 for the per-file check, blake3 for the key and tree.* xtask runs in the dev profile, where
  blake3's portable code hashes about 20 MB/s (measured: 11 s for 200 MB) and made restore of
  0.53 GiB take 9 s; XXH64 is 60 lines in `archive.rs`, checked against the reference values, and
  guards against damage, which is all it is for (the cache folder is the user's own).
- *Workspace units: same folder, same tree, current by Cargo's rule, inputs in the tree.* Cargo judges path units
  by file times and bakes the folder into them, so this is the narrowest rule that cannot hand back
  a stale crate. The fixture test proves the three ways it can go wrong (edited source, moved
  checkout, an ignored input) rebuild the crate. Reusing unchanged workspace crates across trees
  would need each unit's inputs hashed at snapshot time: a follow-up, below.
- *Uplifted copies are not stored.* Cargo links `target/debug/<bin>` again from `deps` even for a
  fresh unit (checked here), so storing them would only double their size.
- *Not in the key:* `RUSTC_WRAPPER` (sccache returns rustc's bytes) and `RUSTUP_TOOLCHAIN` (rustup
  sets it for what it runs; `rustc -vV` names the toolchain), which otherwise made `cargo run` and a
  direct `xtask` run miss each other. Files in the checkout are named by their path in it, so
  worktrees share a key.
- *A miss exits 0* so a script can always run `restore` before building; `--require` exits 3.
  Restore refuses a non-empty target unless `--replace`, because replacing it is the user's call.
  `--workspace` lets another checkout's built xtask restore a new worktree without first building
  xtask there (about 30 s).
- *sccache is not wired into `xtask ci`.* `cache env` prints the lines; `xtask build` and
  `hot-build` already use it when `build.sccache` is on, unchanged. Cargo has no stable cache
  shared between checkouts, so sccache is that cache.

Measured on this container (4 cores), `CARGO_INCREMENTAL=0`, debug info off:
- `cargo test -p xtask` (195 + 1 tests, all pass every way): clean 36.1 s; `cache snapshot` 3.2 s
  (6.8 s with `cargo run`), 0.53 GiB of target stored in 0.14 GiB; after `rm -rf target`,
  `cache restore` 1.6 s (34.8 s with `cargo run` building xtask first) and the tests 5.1 s with
  nothing compiled; in another worktree of the same commit, restore 1.0 s (0.38 GiB, third-party
  only) and the tests 16.9 s against 28.6 s from clean there (xtask built for the restore).
- The full gate (`xtask ci`; cargo-deny ran, Miri and the browser smoke were skipped as not
  installed) at 0fc9d6a: from a clean target `ci ok` in 6309 s, leaving 27 GiB of target.
  `cache snapshot` (the a9afe15 rule) took 185 s and stored 26.15 GiB of it (less `ci`, `tmp` and
  uplifted copies) in 6.28 GiB, 2508 of 2531 workspace units reusable. After `rm -rf target`,
  `cache restore` put back 27780 files in 61.5 s. The gate from there: `ci ok`, the same skips,
  5007 s. Its compile lines fell from 2375 to 520: clippy took 1.5 s instead of about 20 minutes
  and the main test step compiled 9 crates (units whose inputs a test had rewritten after they
  were built, and the crates after them); the rest is `test with debug info` (276, in its own
  folder, which it deletes after every run by design) and the determinism double run (199). What
  is left is running the tests: 75 minutes of the test step on four cores. Every step passed, as
  from clean.

Still open:
- Person check (delegated, Decision Maker, 2026-12-02): approved, reviews/done-sweep/batch34-ruling.md P6; Windows, macOS and sccache: Carried to VER-23 (reviews/done-sweep/batch34-ruling.md P1). The key's inputs (`key.rs`: the files and the environment variables that change
  outputs). A variable that changes outputs and is in neither the key nor Cargo's fingerprints
  would give a stale third-party crate.
- Person check (delegated, Decision Maker, 2026-12-02): approved, reviews/done-sweep/batch34-ruling.md P6. CONTRIBUTING's "Warm builds" and `docs/agents.md`'s new paragraph, which tell
  agents how to start.
- Workspace crates of another tree or folder are always rebuilt. Keeping the unchanged ones needs
  each unit's inputs hashed at snapshot time and checked at restore (dep-info and
  `rerun-if-changed`), and a check that nothing baked the old folder in (`CARGO_MANIFEST_DIR`).
  A follow-up WP if the measured time is worth it.
- Third-party units keep their build times, so on a machine whose `CARGO_HOME` sources were
  unpacked after the snapshot was built Cargo rebuilds them (a miss, not an error). That matters
  for BUILD-35's shared snapshots.
- A unit is current when each of its inputs is older than its start, Cargo's own rule. A file whose
  time is set back after a build defeats that, as it defeats Cargo itself. A first version judged
  units against the newest file of the whole tree; the gate's own tests rewrite tracked fixtures
  (same bytes, new times), which left 306 of 2531 workspace units reusable. Per unit, 2508 are.
- sccache is not installed here: `cache env` and `status` ran only in the "not installed" case.
- Linux only; macOS and Windows (where `--replace` from `cargo run` cannot move the running
  program's folder; `--workspace` is the way there) were not run.
- No layer map change: xtask gains `euc_compress` and `blake3` (workspace dependencies) and the
  dev-dependency `euc_verify_harness`.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-02): `reviews/done-sweep/batch34-ruling.md` row 4, with `reviews/done-sweep/retro-b34-prs.md` §3; its checks decided (P6); D3 for BUILD-35; carry: Windows, macOS and sccache to VER-23 (P1); record `reviews/done-sweep/BUILD-10.md`, on the full ci with Miri at main 370b9143 (`ci-logs/p4w/main-370b9143-ci.log`, tree 4cf75527) and the runs at 370b9143 in `ci-logs/sweep2/extra-b34.log` (the standing rule, condition 2). Every dependency is `done`.

### BUILD-11 Remote execution for rustc

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | XL | BUILD-10 | todo |

**Scope.** Remote execution behind `build.remote_exec`, one action kind (rustc) first, with
bit-identical outputs against local on a 20-crate sample.

**Spec.** Task slicing step 9.

### BUILD-12 Forge status hook

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | BUILD-08 | blocked: decision (credentials and status writes to the forge) |

**Scope.** Post `CiReport` results as pull-request statuses when a person runs the checks locally.
A person decides how credentials are held; the studio's network rule (AGENTS.md) applies.

**Spec.** Task slicing step 7.

### BUILD-13 Release matrix as pipeline data

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | BUILD-08 | done |

**Ruling.** `reviews/build13-ruling.md` (Decision Maker, 2026-12-18) split the WP: BUILD-13 is the
release matrix for PC, dedicated server and web, with no console rows; the cargo-vet store is
BUILD-48, signature checks on vet imports BUILD-49, and console rows BUILD-50. The ruling is the
qa-lead sign-off (delegated) for the matrix file's six rows only; a later row change needs a
person.

**Goal.** Every build the engine ships is a row of data, so a check can run per shipping triple
(BUILD-18) and `xtask build` can build a row by name. Nothing release-shaped existed: triples were
hard-coded in `PlatformTarget::triple` (euc_package), `server.rs`'s `WEB_TARGET` and `web.rs`'s
`TARGET`, no profile set `target`, and `xtask build` had no target flag.

**Read first.** `reviews/build13-ruling.md`; `euc_build`'s `profile.rs`; `xtask/src/build.rs`;
`euc_package`'s `target.rs` (`PlatformTarget::tag`, `triple`); `xtask/src/server.rs`
(`WEB_TARGET`) and `web.rs` (`TARGET`).

**Data.** `engine/ci/release-matrix.ron`, protected under `engine/ci`, carrying
`// Approved: reviews/build13-ruling.md, qa-lead (delegated, 2026-12-18)`:

| name | kind | profile | target |
|---|---|---|---|
| `windows-x86_64` | Client | `client-ship` | `x86_64-pc-windows-msvc` |
| `linux-x86_64` | Client | `client-ship` | `x86_64-unknown-linux-gnu` |
| `macos-aarch64` | Client | `client-ship` | `aarch64-apple-darwin` |
| `server-linux-x86_64` | Server | `server-ship` | `x86_64-unknown-linux-gnu` |
| `server-linux-aarch64` | Server | `server-ship` | `aarch64-unknown-linux-gnu` |
| `web-wasm32` | Web | none | `wasm32-unknown-unknown` |

A native row's name is its `PlatformTarget::tag()`. The web row is there because PKG-24 ships a
web package; `xtask web` builds it, not a profile.

**API.** `euc_build::release`, re-exported at the crate root:

```rust
pub const RELEASE_MATRIX: &str = "ci/release-matrix.ron";
pub enum ReleaseKind { Client, Server, Web }            // serde; no Console variant
pub struct ReleaseRow { pub name: String, pub kind: ReleaseKind, pub target: String,
                        #[serde(default)] pub profile: Option<String> }
pub struct ReleaseMatrix { pub rows: Vec<ReleaseRow> }
impl ReleaseMatrix {
    pub fn load(workspace: &Path) -> Result<Self, String>;
    pub fn parse(text: &str) -> Result<Self, String>;
    pub fn check(&self, profiles: &[BuildProfile], known_targets: &[&str]) -> Result<(), String>;
    pub fn row(&self, name: &str) -> Option<&ReleaseRow>;
    pub fn triples(&self, kinds: &[ReleaseKind]) -> Vec<&str>; // sorted, deduplicated
}
```

`check` lists every problem, one per line: an empty matrix, a duplicate name, a target not in
`known_targets`, a Client or Server row whose profile is missing, does not ship, is on another
side or pins another `target`, a Web row with a profile or a non-`wasm32-*` target, and a second
Web row. `euc_build` runs nothing: xtask passes in `rustc --print target-list`.

Consumers: `cargo run -p xtask -- release-matrix [--json]` loads and checks the matrix against the
profiles and rustc's list, then prints it; `xtask build --row <name>` puts the row's profile and
target into the plan, so the closure, feature-tree and graph checks run for that triple and
`--dry-run` shows `--target <triple>`, and it refuses a `--profile` naming another profile and a
Web row; `triples(&[Client, Server])` is what BUILD-18 calls. No new pre-merge step (the checks
are tests in the `test` step), `deny.toml` unchanged, and no settings.

**Tests.** `euc_build`: `the_engine_release_matrix_loads`,
`a_row_must_name_a_shipping_profile_of_its_side`, `a_web_row_names_no_profile_and_a_wasm_target`,
`duplicate_row_names_are_refused`, `a_profile_pinned_to_another_triple_is_refused`,
`an_unknown_target_is_refused`, `a_console_row_is_refused_until_it_has_a_wp` and
`every_native_row_is_a_packaging_target`. `xtask`: `the_engine_release_matrix_passes_its_check`,
`every_release_row_passes_its_shipping_checks`, `the_web_row_is_the_browser_target` and
`build_row_arguments_parse`.

**Done when.** `cargo test -p euc_build -p xtask`; `release-matrix` prints six rows;
`build --row windows-x86_64 --dry-run` passes and shows `--target x86_64-pc-windows-msvc`;
`build --row web-wasm32` is refused; `check-plan` and `check-settings` pass; and
`cargo run -p xtask -- ci` ends `ci ok`, with any `--allow-missing` named in the PR.

**Built (review).** `engine/ci/release-matrix.ron` with the six rows and the approval line;
`euc_build::release` (`src/release.rs`) with the API above, re-exported at the crate root;
`xtask release-matrix [--json]` (`xtask/src/release.rs`), which prints the rows and
`release matrix: 6 rows, 4 native triples`; and `xtask build --row <name>` (`xtask/src/build.rs`),
which checks the matrix first, then builds the row's profile with `target` set to the row's
triple, so a shipping MSVC row gets `clang-cl` and the link-time strip as PKG-23 and TELE-06 say.
`web.rs`'s `TARGET` is `pub(crate)` for the web-row test. Every listed test is in place; every
Client and Server row passes its shipping checks offline.

**Still open.** A
real cross build needs the target's standard library and C toolchain, which is the caller's
business. Rows beyond these six, consoles included (BUILD-50), need a person. `deny.toml`'s
`webpki-root-certs` exception still calls wasm32 "a target the engine does not ship"; the exception
holds (browser builds link no TLS, BUILD-31), and rewording it is the licence owner's change.

**Spec.** [Evolution path](../../modules/build-ops/build-system.md#evolution-path) v3;
`reviews/build13-ruling.md`.

**Done.** Marked done on the owner's instruction (2026-12-22): `reviews/done-sweep/sweep10.md`. Built in #1112. Base: main `5221c13d9` passed the full `xtask ci` (tree `324a411d`; recorded on #1132; `ci ok`, Miri and cargo-deny run). Every dependency is `done`.

### BUILD-14 v3 hermetic builds

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P7 | XL | BUILD-11 | todo |

**Scope.** Hermetic REAPI for link and cook-worker actions.

**Spec.** [Evolution path](../../modules/build-ops/build-system.md#evolution-path) v3.

### BUILD-15 Games in their own repositories

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3c | XS | — | done |

**Goal.** A person or agent starting a game in its own repository finds one page that says how to
depend on the engine, and an old toolchain fails with a message that names the version.

**Read first.** `CONTRIBUTING.md`, `engine/README.md`, `engine/rust-toolchain.toml`,
`engine/Cargo.toml`; the studio's root `Cargo.toml` if you have access (it is the first such
consumer). Background (optional, outside this repository): the requesting game's notes; this WP is
complete without them.

**Change.** New `docs/games.md`; a link to it from `README.md`, `AGENTS.md` (the paragraph on
games) and `docs/agents.md`; `rust-version = "1.99"` in `engine/Cargo.toml`'s
`[workspace.package]`, and `rust-version.workspace = true` in every member's `[package]`. Cargo
inherits package keys one by one, and no member inherits `rust-version` today.

**API.** None.

**Steps.** `docs/games.md` covers, briefly:
1. Dependencies: `git = "https://github.com/olliechap/eucalyptus"` with a `rev` pin in the game's
   `[workspace.dependencies]`. Cargo finds a package by name anywhere in a git repository (the
   Cargo book, "Specifying dependencies from git repositories"), which is why the crates resolve
   from `engine/crates/...` with no manifest at the repository root; there will not be one.
   Bumping the engine is changing the `rev`.
2. Toolchain: the engine's `rust-toolchain.toml` version in the game's own; edition 2024 needs
   1.85 at least, and `rust-version` makes Cargo say so.
3. While the engine repository is private: `net.git-fetch-with-cli = true` in the game's
   `.cargo/config.toml` (Cargo's built-in git supports only part of git's configuration and
   authentication), a read-only credential through git's own configuration, and the same in
   CI from a repository secret. No token is ever written into the repository.
4. System packages: the C and C++ compiler the asset pipeline's native crates need, CMake for
   libopus unless the game turns Opus off (AUD-12), and the Linux packages `CONTRIBUTING.md`
   lists. Mesa's lavapipe (`mesa-vulkan-drivers`) is enough for offscreen shots.
5. Where a game writes the engine changes it needs: its `docs/engine-improvements.md`.
6. Features a 2D game turns off (`world`, KERN-16; `opus`, AUD-12) once those land.

**Tests.** None (docs and one manifest key). `cargo metadata` must still resolve.

**Settings.** None.

**Done when.** `cargo run -p xtask -- ci`; every workspace member's `rust_version` in `cargo
metadata --format-version 1` is `1.99`; the page's commands are copied from a working game (the
studio's repository).

**Review.** No token, secret or real credential text in the page, even as an example value; the
page states what is true today and marks the private-repository steps as temporary.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-20): `reviews/done-sweep/layer0-ruling.md`, question 1, the BUILD-15 row, on `main` a22556d5 (`ci-logs/done-sweep/main-ci-a22556d5-r2.log`, "ci ok"). Every dependency is `done`.

### BUILD-16 Ship feature-graph check

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| M1 | S | BUILD-07, MEM-05 | done |

**Scope.** `xtask build` for a profile that ships checks the resolved feature graph (`cargo tree -e
features` or `cargo metadata`), not only the profile's own feature list, and refuses it when
`euc_memory/leak-sampling` or any feature in `DEV_ONLY_FEATURES` appears, naming the crate that
turned it on. Today a game crate passed with `-p` that depends on `euc_diagnostics` with `tools`, or
on `euc_memory` with `leak-sampling`, would compile the leak sampler into a shipping build. Also
build `euc_memory` without `leak-sampling` in `xtask ci`, since `cargo test -p euc_memory` turns the
feature on through its dev-dependency on itself and never compiles the stub. `euc_transport/tools`
(insecure dev tokens, TRAN-04) is among the features a shipping or game crate must not turn on, and
`xtask ci` gains a step that tests `euc_transport` with no default features: the workspace build
turns `tools` on through `euc_engine_mcp`, so today CI never builds transport without it.

**Spec.** Module spec Profiles that matter; `euc_build::profile`;
`reviews/mem01-04-protected-review.md`, #111 (follow-up F5).

**Done when** (added at marking by delegated review, Decision Maker, 2026-11-21, recording what
`reviews/m1-batch-pr350-review.md` accepted). `cargo test -p euc_build -p xtask`; `cargo run -p
xtask -- ci`, including its "clippy memory without leak sampling" and "test transport without
tools" steps; `cargo run -p xtask -- build --profile client-ship -p euc_engine_mcp --dry-run` is
refused, naming `euc_memory/leak-sampling` and `euc_transport/tools` and the crate that turned each
on (`the_workspace_shipping_profiles_pass_their_checks`).

**Built (review).** As scoped, through `cargo tree -e normal,features --prefix depth -f "{p}"`.
`euc_build::dev_features_in_tree` parses it: a workspace crate is one listed with a path, so a
registry crate's own feature called `tools` is not counted, and the enabler is the node one
level up. `BuildProfile::check_feature_tree` turns that into the refusal, and `xtask build` runs
it for every crate a shipping profile builds. Tests:
`a_dev_feature_deep_in_the_graph_is_found_with_who_turned_it_on` and, in xtask,
`client-ship -p euc_engine_mcp` refused for `euc_memory/leak-sampling` and `euc_transport/tools`;
the workspace's shipping profiles still pass. New ci steps: "clippy memory without leak
sampling" (`clippy -p euc_memory --lib`) and "test transport without tools".

After review: one `cargo tree --locked` for every crate the build compiles, with the profile's
`--target` (`the_feature_check_reads_the_profiles_target`); a crate named `euc_*` counts from any
source, so a game on the engine by git is checked too (a git fixture line in the parser test).

**Done.** Marked done by delegated review (Decision Maker, 2026-11-21): `reviews/done-sweep/batch15-ruling-b.md` B4, with the Done when line added from `reviews/m1-batch-pr350-review.md`:251 and its qa-lead sign-off for `engine/ci/pre-merge.ron` (:226 to :228) confirmed; record `reviews/done-sweep/BUILD-16.md`, on `main` cd2c9ecc (`ci-logs/done-sweep/main-ci-cd2c9ecc.log`, "ci ok", no skips; the code was read at cd2c9ecc). Every dependency is `done`.

### BUILD-17 Commit the engine's Cargo.lock

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3c | S | MCP-17 | done |

**Goal.** The engine commits `engine/Cargo.lock`, `xtask ci` fails when a change leaves the lock
different from the committed one, and a game made by `games_create` starts from the crates.io
versions the engine's checks ran. Today `engine/.gitignore` ignores the lock, so every checkout,
CI run and new game resolves its own versions.

**Read first.** `engine/.gitignore` and `engine/fuzz/.gitignore`; `engine/ci/pre-merge.ron`,
`CiStep` in `euc_build::ci` and `ci()` in `xtask/src/main.rs` (every step runs with `engine/` as
its working directory); `CONTRIBUTING.md`; `docs/games.md`; MCP-17's Built paragraph, the
engine-mcp spec's `games_create` text and `euc_knowledge::new_game` (`scaffold.rs`, with the README
Building text, and `tests.rs`, whose fixtures copy the engine's `.gitignore`); `euc_script/build.rs`
(its fingerprint hashes `engine/Cargo.lock`); the agent-orchestration spec's Workspaces section
and invariant 2, and `NEVER_WRITTEN` in `euc_agents::plan`. This WP is the dedicated dependency task
that invariant names (Ollie scheduled it on 2026-10-30; `reviews/mcp17-pr254-review.md` on the
project mount).

**Change.** `engine/.gitignore` drops its `Cargo.lock` line (`engine/fuzz/.gitignore` keeps the
fuzz workspace's lock out), and `engine/Cargo.lock` is committed. A new `xtask check-lockfile`
runs as the first step of `engine/ci/pre-merge.ron`: `(name: "lockfile", step:
Xtask(["check-lockfile"]))`. `CONTRIBUTING.md` gets the lockfile rules. `docs/games.md`, the
engine-mcp spec, MCP-17's Built paragraph, and the README Building text and a comment in
`euc_knowledge/src/new_game/scaffold.rs` stop saying the engine commits no lock;
`euc_knowledge/src/new_game/tests.rs` keeps a case with no lock. The agent-orchestration spec gets
one Open question (step 5). The build-system spec's Implementation status and `progress.md` row 50
say what was built.

**API.** None. `check-lockfile` is an xtask subcommand, and its code is private to xtask.

**Steps.**
1. Delete any local `engine/Cargo.lock`, then run `cargo generate-lockfile` from `engine/` with the
   pinned toolchain. Resolver 3 picks the newest versions that fit `rust-version` 1.99, as a fresh
   checkout of `main` does today. Run the full `cargo run -p xtask -- ci` on that lock and commit
   it. If a fresh resolve fails a check, pin the crate back with `cargo update -p <crate>
   --precise <version>` and name it in the PR. Never hand-edit the lock.
2. `xtask check-lockfile` runs from `engine/`, with paths relative to it (git reads a pathspec
   relative to the working directory, so `engine/Cargo.lock` would match nothing there). It fails
   when:
   - `git ls-files --error-unmatch -- Cargo.lock` fails: the lock is not tracked (`git status`
     does not list a lock that `.gitignore` hides either);
   - `git diff --quiet -- Cargo.lock` fails: Cargo rewrote the lock after it was staged or
     committed. `cargo run -p xtask` resolves the workspace before `ci` starts and rewrites a
     stale lock without a word, so this is the check that catches a stale committed lock;
   - `cargo metadata --locked --format-version 1` fails: the lock is stale and nothing has
     rewritten it yet (xtask run directly, not through `cargo run`).
   Each failure says to commit the lock Cargo writes in the same change as the manifest edit that
   caused it. Outside a git checkout, the git checks are skipped and the step says so.
3. `CONTRIBUTING.md`, under Making a change: a change that edits a manifest commits the lock change
   Cargo makes with it. That includes a new crate and a new dependency between workspace crates,
   not only third-party ones. Bump one crate with `cargo update -p <crate>`. A bare `cargo update`
   is a change of its own, made only to refresh dependencies. A change to third-party entries runs
   cargo-deny (installed, not skipped) and says so in the PR. Never merge a conflict in
   `Cargo.lock` by hand: take `main`'s lock (`git checkout origin/main -- Cargo.lock` from
   `engine/`) and run `cargo metadata` to add the branch's changes back.
4. Docs: `docs/games.md` and the README text `games_create` writes say that a new game starts from
   the engine's lock at its rev and that the first build trims it to what the game uses, and that
   moving the rev means taking the engine's lock at the new rev. Keep "when the commit has one": a
   game pinned before this WP has none. MCP-17's copy logic needs no change. Its test fixture
   copies the engine's `.gitignore`, so after this WP the fixture's first commit has the lock: give
   the no-lock case a fixture `.gitignore` of its own that ignores `Cargo.lock`, and keep the case
   where the commit has a lock.
5. Agent orchestration: once the lock is committed, a task that adds a crate or any dependency edge
   changes `engine/Cargo.lock`, while invariant 2 and `NEVER_WRITTEN` keep the lock out of every
   write set. Nothing calls `Workspace::check_write_set` yet, and the `dependency` gate already
   fires on the manifest change, so nothing breaks today. Add an Open question to the
   agent-orchestration spec's Risks and open questions with the rule AGENT-16 would apply: the lock
   may be in a write set only together with a `Cargo.toml`, a lock change keeps raising the
   `dependency` gate, and a lock-only change stays a dedicated task with a person's approval. Do
   not change `euc_agents`.

**Tests.** In xtask, each in a temporary git repository holding a one-crate workspace with no
dependencies (no network): `lockfile_check_refuses_an_untracked_lock` (the lock ignored by a
`.gitignore`), `lockfile_check_refuses_a_rewritten_lock` (the working-tree lock differs from the
index), `lockfile_check_refuses_a_stale_lock` (`--locked` fails on a lock that misses the crate),
and `lockfile_check_passes_a_clean_checkout`. In `euc_knowledge`,
`a_game_in_its_own_repository_pins_the_engine_by_git` passes with both its no-lock and lock cases.

**Settings.** None.

**Done when.** From `engine/`: `cargo run -p xtask -- ci` on a clean clone of the branch leaves
`git status --porcelain` empty; `git ls-files --error-unmatch Cargo.lock` succeeds;
`cargo test -p xtask -p euc_knowledge` passes; and a game made by `games_create` with `engine_rev`
set to the branch head (through a `file://` clone) has a `Cargo.lock`, and after its first
`cargo metadata` every registry package it still lists has the version the engine's lock pins.

**Review.** The lock is generated, not hand-edited: a fresh resolve of `main`, plus any `--precise`
pins the PR names, with `xtask ci` and cargo-deny passing on it. The new step adds no build and no
network access beyond what the build steps already make. Run the step yourself, from `engine/`,
with a stale lock and with an ignored lock. `engine/ci/pre-merge.ron` is a protected area: qa-lead
approves the new step. The lock change raises the `dependency` gate (licence-owner).

**Built.** `xtask check-lockfile` in `xtask/src/lockfile.rs`, first in `engine/ci/pre-merge.ron`
as `lockfile`, with the four tests above in temporary git repositories. `engine/Cargo.lock` comes
from a fresh `cargo generate-lockfile` of `main` with no `--precise` pins, and `xtask ci` and
cargo-deny pass on it. The `.gitignore` line, `CONTRIBUTING.md`, `docs/games.md`, the engine-mcp
spec and MCP-17's Built paragraph, the README text and comment in `scaffold.rs`, the
`euc_knowledge` fixture's own `.gitignore` for the no-lock case, and the agent-orchestration
Open question are as Change and Steps say. `euc_agents` is unchanged.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-20): `reviews/done-sweep/batch6-ruling-b.md` B5, on the logged `games_create` run (`ci-logs/done-sweep/build17-games-create-384b00c8.log`: a Cargo.lock and 0 differing versions); the qa-lead's sign-off for the `lockfile` step and the licence owner's for the committed lock cited from `reviews/build17-pr259-review.md`:134 and :135; record `reviews/done-sweep/BUILD-17.md`, on `main` 384b00c8 (`ci-logs/netc25-pr2/netc25-pr2-ci-893ad8d3.log`, PR #509's head 893ad8d3, engine tree 06c255b8 equal to main's, "ci ok"). Every dependency is `done`.

### BUILD-18 Async-runtime check per shipping triple

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | S | BUILD-13 | review |

**Goal.** `check-server` also runs the server and async-runtime checks on the exact dependency tree
of every triple the engine ships. The pass over every native target at once stays: KERNEL-D8
covers every native target, including ones not shipped yet. The release matrix ships a web build
(`web-wasm32`, BUILD-13), so the WebAssembly exemption narrows: wasm32 is checked like any other
triple.

**Read first.** `xtask/src/server.rs` (`check_server`, `check_async_runtime`, `NO_ASYNC_RUNTIME`,
`Platforms`, `web_metadata`, `web_resolve`); BUILD-31 (why `--filter-platform` alone is not
exact); `euc_build::ReleaseMatrix::triples`; `engine/ci/release-matrix.ron`.
`reviews/onln01-pr282-review.md` (ruling 1, follow-up F3) is on the project mount, not in the
repository; it could not be read, so this follows the outline and the code.

**Change.**
- `server.rs`: `web_resolve`'s work moves to a resolve for any triple (`target_metadata`:
  `cargo metadata --filter-platform <triple>`, less every dependency declaration whose `cfg` does
  not hold there by `rustc --print cfg`). `web_metadata` and `web_resolve` call it.
- `check_release` reads the release matrix and, for each triple, runs the server check, the
  `SERVER_BUILDS` checks (native triples only) and the async-runtime check with every edge
  followed. Each problem names its triple. A matrix with no Client or Server triple is an error.
- `main.rs`: `check-server` runs it after the two checks it has, so ci's "server check" step does.
- `engine/ci`, `layers.ron`, `deny.toml`, `NO_ASYNC_RUNTIME` and the first pass do not change.

**API.** xtask is not a library; these are its `server` module's items:

```rust
pub fn target_metadata(root: &Path, triple: &str) -> Result<Value, String>;
pub fn check_release(root: &Path) -> Result<usize, String>; // triples checked
```

**Tests.** In `xtask` (`server::tests`), on synthetic metadata resolved with this toolchain's cfgs:
- `a_runtime_one_shipping_triple_links_is_refused_for_that_triple`: tokio under `cfg(windows)` fails
  on Windows with the triple and the path, for the crates and for a server build, and passes on
  Linux; the pass over every native target still refuses it.
- `the_browser_triple_has_no_webassembly_exemption`: tokio under `cfg(target_family = "wasm")`
  passes the first pass and a native triple, and fails on wasm32.
- `presentation_code_one_shipping_triple_links_is_refused_for_that_triple`: cpal for one triple.

And on the real workspace, `every_shipping_triple_passes_the_server_and_runtime_checks`: five
triples pass, and a check for wgpu in place of a runtime fails on Windows, so it is not vacuous.

**Settings.** none.

**Done when.** `cargo test -p xtask`; `cargo run -p xtask -- check-server` names five shipping
triples; `check-plan` passes.

**Review.** The first pass walks as it did; no exemption applies on a triple's own resolve;
`engine/ci` is unchanged.

**Built (review).** As under Change. The matrix's five triples pass: `aarch64-apple-darwin`,
`aarch64-unknown-linux-gnu`, `x86_64-pc-windows-msvc`, `x86_64-unknown-linux-gnu` and
`wasm32-unknown-unknown`. `cargo tree` agrees that the client reaches no runtime on Windows, macOS
and Linux on Arm. Cost: `check-server` takes 5.5 s where it took 1.6 s (debug build, the shared
4-core container), about 0.8 s a triple. Provisional on BUILD-13 (review).

What the pass adds: on a native triple it follows a subset of the first pass's edges, unless the
first pass leaves out an edge as WebAssembly-only that a native target does ask for. It guards
that exemption. On wasm32 it is the only check of every shared, server and client crate; BUILD-31's
checks cover the browser client's builds.

Still open:
- Person check: compare with `reviews/onln01-pr282-review.md`'s follow-up F3.

**Spec.** `reviews/onln01-pr282-review.md` (ruling 1, follow-up F3) on the project mount;
`NO_ASYNC_RUNTIME` in `xtask/src/server.rs`.

### BUILD-19 Fail ci when cargo-deny is missing

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | S | BUILD-08 | done |

**Scope.** `xtask ci` fails when a step's `requires` tool is missing, unless the run passes
`--allow-missing deny` (or a like opt-out, which also covers a machine that cannot reach the
advisory database). An opted-out step is recorded as `skipped` in `target/ci/report.json`, and the
last line names every skipped step, for example `ci ok (skipped: cargo deny, not installed)`.
cargo-deny below 0.20 (the schema `deny.toml` is written against) counts as missing.
`CONTRIBUTING.md` "Setting up" lists `cargo install cargo-deny --locked --version 0.20.2` as a
required step. Optional: fail on a passed `review by` date in a `deny.toml` ignore reason.
`.github/workflows/engine.yml` moves from cargo-deny 0.18.9 to 0.20.2 when its owners next touch it.

**Spec.** `reviews/denyadv-pr322-review.md` (process gap) on the project mount; module spec
Implementation status (CI graph as data) and the tool table's `cargo-deny` row;
`engine/ci/pre-merge.ron`.

**Done when** (added at marking by delegated review, Decision Maker, 2026-11-22). `cargo test -p euc_build`; `cargo run -p xtask -- ci`, whose last line is exactly `ci ok`.

**Built.** `xtask ci --allow-missing <tool>` (repeatable or comma-separated); without it a step
whose `requires` tool is missing fails the run with the install command and the opt-out. cargo-deny
below 0.20 counts as missing (`euc_build::tool_floor`, `tool_missing`). An opted-out step is
`skipped` in `target/ci/report.json` with its reason, and the last line is
`CiReport::ok_line`, for example `ci ok (skipped: cargo deny, not installed)`. `CONTRIBUTING.md`
"Setting up" lists `cargo install cargo-deny --locked --version 0.20.2`, and its checks section
names the opt-out; `euc_build::install_hint` installs `RECOMMENDED_DENY` (0.20.2). From the
review (PR #395): `.github/workflows/engine.yml` pins cargo-deny 0.20.2 (a protected edit signed by
the Decision Maker as qa-lead, delegated), and `AGENTS.md`'s Checks paragraph says cargo-deny 0.20
or newer must be installed. The optional `review by` check is a follow-up; `engine/ci/pre-merge.ron`
is unchanged.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-22): `reviews/done-sweep/batch22-ruling-a.md` A1, with the architect sign-off (delegated) for `.github/workflows/engine.yml` beside the qa-lead's (`reviews/build19-pr395-review.md`:24), with the Done when line added; record `reviews/done-sweep/BUILD-19.md`, on `main` f067433d (`ci-logs/done-sweep/main-ci-f067433d.log`, "ci ok", no skips; the code was read at 7a3d230c; main's later changes, #574 (`euc_package`) and #572 and #575 (`euc_animation`, `euc_gameplay_net`), are tested with their dependents in `ci-logs/pkg21-targeted-e7a865c.log` and `ci-logs/anim08-pr2-targeted-r2.log`). Every dependency is `done`.

### BUILD-20 ci runs the debug-sensitive crates with debug info on

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | S | BUILD-08 | done |

Filed from reviews/onln16-pr428-review.md (evidence rule, 4). `xtask ci` runs with whatever
debug setting the environment gives it, and a container that cannot fit a debug-on build runs
it with debug info off; the TELE-06 `.debug_gdb_scripts` bug passed ci that way.

**Scope.** One `xtask ci` step runs `cargo test` with no `CARGO_PROFILE_*` override, in its own
target directory that the step deletes afterwards, for the crates whose behaviour depends on
debug info or the binary's layout: `euc_package`, `euc_diagnostics`, `euc_platform`,
`euc_telemetry` and `euc_anticheat_integrity`. The ci report's header states the debug setting
of the main run (`debug: CARGO_PROFILE_DEV_DEBUG=<v> CARGO_PROFILE_TEST_DEBUG=<v>`, or `debug:
profile defaults`). `engine/ci` is protected: Ollie approved adding exactly this one step as qa-lead (2026-11-24,
message cmsg_01LTfZgig7JEGHXLqUk7Vi144sZdPmVGqQ7dnecJ6UQ1Nf; reviews/done-sweep/batch-m6-ruling.md Q1).

**Tests.** The step's crate list is the one above; the step removes its target directory on
success and on failure; the report names the debug setting.

**Done when.** `cargo test -p xtask -p euc_build`; `cargo run -p xtask -- ci`.

**Built.**
- **The step.** `engine/ci/pre-merge.ron` gains `test with debug info`, `Xtask(["debug-test"])`, right after `test`. `xtask debug-test` (`xtask/src/debug_test.rs`) runs `cargo test -p` over `euc_build::DEBUG_SENSITIVE_CRATES` (`euc_package`, `euc_diagnostics`, `euc_platform`, `euc_telemetry`, `euc_anticheat_integrity`). It removes every `CARGO_PROFILE_*` variable from the child's environment and sets `CARGO_TARGET_DIR` to `<target>/ci-debug`. `run_and_clean` deletes that directory whether the tests passed or failed, and a directory it cannot delete fails the step.
- **The report.** `CiReport` gains `debug` (`#[serde(default)]`, so older reports still read). `xtask ci` prints it first and writes it in the report: `euc_build::debug_setting` gives `debug: CARGO_PROFILE_DEV_DEBUG=<v> CARGO_PROFILE_TEST_DEBUG=<v>` (with `unset` for one not set), or `debug: profile defaults`.
- **Tests.** `the_debug_sensitive_crates_are_the_build_specs`, `the_debug_line_names_the_main_runs_setting` and `the_report_carries_the_debug_line` (`euc_build`). `the_target_directory_goes_on_success`, `the_target_directory_goes_on_failure` and `the_command_tests_the_listed_crates_without_profile_overrides` (`xtask`). The pipeline test lists the new step.
- **Measured.** In a container, the step took 185 s and peaked at 4.7 GB, then the directory was gone; every test passed with debug info on.
- **Protected.** The `engine/ci` edit is this one step: approved by qa-lead (Ollie) 2026-11-24, thread message cmsg_01LTfZgig7JEGHXLqUk7Vi144sZdPmVGqQ7dnecJ6UQ1Nf (asked first on decision card cmsg_01LTfZgig7JEGHXLqUk7Vi14Fh4ZmPe6yT53vfDPEf82hc, which records no answer).

**Done.** Marked done by delegated review (Decision Maker, 2026-12-02): `reviews/done-sweep/batch-m6-ruling.md` row BUILD-20; MARK WITH FILING (D1); qa-lead approval of the `engine/ci/pre-merge.ron` step `test with debug info`: given by Ollie (2026-11-24, message cmsg_01LTfZgig7JEGHXLqUk7Vi144sZdPmVGqQ7dnecJ6UQ1Nf) and confirmed (delegated, Decision Maker, 2026-12-02), reviews/done-sweep/batch-m6-ruling.md Q1; record `reviews/done-sweep/BUILD-20.md`, on the full ci with Miri at main 370b9143 (`ci-logs/p4w/main-370b9143-ci.log`). Every dependency is `done`.

### BUILD-21 The side check reads every dependency form

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | S | — | done |

**Scope.** `deps_of` (`engine/xtask/src/sides.rs`, around line 212) reads dependency lines with
`split_once('=')`, so a dotted key (`euc_x.workspace = true`) gives the name `euc_x.workspace`,
and a `[dependencies.euc_x]` table is never entered: either form escapes the side check. No
workspace edge uses those forms today (only external crates do, in `euc_memory`), and
`check-server` still catches presentation crates through `cargo metadata`, but a shared crate's
dotted edge to a tool or service crate would pass both checks. Read the sides' edges from the
same `cargo metadata` resolve `check-server` uses, or parse both forms, with a fixture test for
each. Off the P3b → P4 gate. Filed by the BUILD-01 done ruling
(`reviews/done-sweep/batch1-ruling-b.md` B4).

**Built (review).** `sides.rs` reads its edges through `xtask/src/manifest.rs`, the parser
`ci --affected` now shares (BUILD-08's fix): entries, dotted keys, a dependency's own table, with
or without a target, and renames, by the package depended on rather than the key. It parses both
forms rather than reading `cargo metadata`, so the side check's fixture tests stay plain manifest
text; `the_workspace_manifests_read_as_cargo_reads_them` holds the parser to `cargo metadata` on
the real workspace. Test: `every_dependency_form_is_checked` (a dotted key, the table form, the
target table form and both rename forms each fail a shared crate's edge to a tool crate, and none
does as a dev-dependency).

**Spec.** [build-system.md](../../modules/build-ops/build-system.md) (crate sides), BUILD-01.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-20): `reviews/sweep-fixes-pr527-review.md` W4 to W6 ("Per WP after the merge"; it had no done-sweep record, and this review is its full read), with W4's follow-up filed as BUILD-23; merged in #527 (82bd446b), with its logs `ci-logs/sweep-fixes-ci-62cda49.log`, `ci-logs/sweep-fixes-debug-on-62cda49.log`, `ci-logs/sweep-fixes-rhi-extra-62cda49.log`, `ci-logs/sweep-fixes-targeted-0769299.log`, `ci-logs/sweep-fixes-targeted-73324c8.log`, `ci-logs/sweep-fixes-build08-build21-mutations.log`, each "ci ok" with no skips where it is a full run. Every dependency is `done`.

### BUILD-22 Close the determinism lints' gaps

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | S | BUILD-04 | done |

**Goal.** Off the P3b → P4 gate. Filed by the BUILD-04 done ruling (`reviews/done-sweep/batch8-ruling-a.md` A1, the qa-lead's five ways
round the lints).
- Add to `disallowed-methods`: `std::time::SystemTime::elapsed`, `std::time::Instant::elapsed`,
  `getrandom::fill`, `getrandom::u32`, `getrandom::u64`, `rand::rng`, `rand::random` (the rand
  entries `allow-invalid`); give the existing call sites a local allow with a reason.
- Narrow `euc_kernel`, `euc_platform`, `euc_diagnostics` and `euc_transport` to
  `disallowed_types = "deny"`, with local allows for any lookup-only map.
- Extend the side check in `xtask check-deps`: a `shared` or `server` crate must deny both lints,
  unless it is on a short named list (the four above, `euc_io` for methods only, and proc-macro
  crates).

**Tests.** Fixture cases for `SystemTime::now`, `RandomState`, an `elapsed` read and a `getrandom`
call, each failing clippy.

**Spec.** [build-system.md](../../modules/build-ops/build-system.md) (determinism lints).

**Built.** `engine/clippy.toml` adds `std::time::Instant::elapsed`, `std::time::SystemTime::elapsed`, `rand::rng`, `rand::random`, `getrandom::fill`, `getrandom::u32` and `getrandom::u64` to `disallowed-methods` (the rand and getrandom entries `allow-invalid`, since most crates link neither). The existing uses each take a statement-level `#[allow(clippy::disallowed_methods)]` with a comment: wall-time measurements in benches and budget checks (`euc_agent_surface` registry timing and store age, `euc_nav`'s time budget through one `since` helper, `euc_gameplay_net`'s tools-only rewind timing, `euc_verify_bots`, `euc_verify_scenes`' wall-second rows, `euc_online`'s agent call deadline, and the timing tests of `euc_physics`, `euc_netcode`, `euc_anticheat`, `euc_anticheat_integrity` and `euc_gameplay_net`), and keys and ids from OS randomness (`euc_online`'s dev and join keys, `euc_online_svc`'s ids, test keys). `euc_kernel`, `euc_platform`, `euc_diagnostics` and `euc_transport` now deny `disallowed_types`; the only map type they needed was the transport IO's keyed hash, now the alias `KeyedHash` with one allow, since it makes lookup keys only. `xtask check-deps`' side check (`sides::lint_errors`) fails a `shared` or `server` crate whose `[lints.clippy]` does not deny both lints, unless it is a proc-macro crate or, for methods only, in `METHODS_ALLOWED` (`euc_diagnostics`, `euc_io`, `euc_kernel`, `euc_platform`, `euc_transport`); `a_server_crate_must_deny_the_determinism_lints` tests it. The `clock_read` fixture adds `SystemTime::now`, a `RandomState`, and a `getrandom::fill` call through a stand-in `getrandom` path crate (so it builds offline); `xtask/tests/determinism_lints.rs` asserts each of those and the `Instant::elapsed` read fails clippy.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-02): `reviews/done-sweep/batch-m6-ruling.md` row BUILD-22; Security approval of the `euc_anticheat` and `euc_anticheat_integrity` test and dev-dependency changes for `302c1600` (#665): given (delegated, Decision Maker, 2026-12-02), reviews/done-sweep/batch-m6-ruling.md Q3; record `reviews/done-sweep/BUILD-22.md`, on the full ci with Miri at main 370b9143 (`ci-logs/p4w/main-370b9143-ci.log`). Every dependency is `done`.

### BUILD-23 A changed manifest always reaches the manifest cross-check

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | XS | BUILD-21 | done |

**Goal.** Off the P3b → P4 gate. Filed by the BUILD-08 and BUILD-21 fix review (`reviews/sweep-fixes-pr527-review.md` W4).
`xtask/src/manifest.rs` never returns an error, so a dependency shape it misreads is caught only
by `the_workspace_manifests_read_as_cargo_reads_them`, and `ci --affected` runs that test only
when xtask itself is reached.
- Under `--affected`, any changed `Cargo.toml` also selects `xtask`, or selects everything.
- The cross-check calls `cargo metadata --no-deps --offline`, as the test at
  `xtask/src/layers.rs`:173 does, so it needs no network.
- Shapes the reader still misses, each caught by the cross-check if a member ever uses one: a
  rename inherited from `[workspace.dependencies]`, a multi-line inline table, the top-level
  `dependencies.x = …` and `[target.x]` with `dependencies = { … }` forms, and an escaped quote
  before a `#` inside a string.

**Tests.** A changed member `Cargo.toml` under `--affected` selects `xtask`.

**Spec.** [build-system.md](../../modules/build-ops/build-system.md).

**Built.** `affected_crates` adds `xtask` whenever a changed path is a `Cargo.toml` (a change to the workspace manifest already selects everything), so under `--affected` a changed member manifest always runs `the_workspace_manifests_read_as_cargo_reads_them`. That cross-check now calls `cargo metadata --no-deps --offline` (`server::local_metadata`), so it needs no network. The shapes the reader still misses are unchanged and stay caught by the cross-check if a member uses one. Test: `ci::tests::a_changed_manifest_selects_xtask`.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-02): `reviews/done-sweep/batch-m4-ruling.md` row BUILD-23; record `reviews/done-sweep/BUILD-23.md`, on the full ci with Miri at main 370b9143 (`ci-logs/p4w/main-370b9143-ci.log`). Every dependency is `done`.

### BUILD-24 Test-only features never reach a shipped game build

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | — | done |

**Goal.** Off the P3b → P4 gate. Filed by the Decision Maker's ruling on PR #538
(`reviews/plat02-plat05-pr538-review.md` Q6, Q13). `xtask check-test-hooks` refuses test-only cargo
features (such as `euc_platform`'s `test-crash-gate` and `test-net`) in the workspace's normal
build, but nothing checks a game's own build: a game crate could turn one on and ship it.
- Add the check where a game build is made, in xtask or the packaging step: resolve the features of
  the build being packaged and refuse any test-only feature, naming the crate that turned it on.
- Keep the list of test-only features in one place, read by both checks.

**Read first.** The module spec's crate sides, profiles and `check-test-hooks` paragraphs;
[`docs/games.md`](../../../games.md) (a game is its own workspace and depends on the engine by
git); `engine/xtask/src/soak.rs` (`check-test-hooks`); `engine/xtask/src/build.rs` and
`euc_build::BuildProfile::check_feature_tree` (BUILD-16, the shipping profiles' dev-only feature
check); `xtask package` in `engine/xtask/src/main.rs` and `build_release` in
`euc_package/src/bin/euc-package.rs`; `euc_package::server_image::is_test_only_feature` (PKG-18).

**Change.**
- `euc_build::test_features`: the one test-only rule (`TEST_FEATURE_PREFIX`, `TEST_ONLY_FIXTURES`,
  `is_test_only_feature`), read by `check-test-hooks` and the shipping checks.
- `euc_build::ship`: the shipping feature rule for any build, from `cargo tree` output the caller
  runs, refusing a dev-only or test-only feature of an engine or workspace crate and naming what
  turned each on. `BuildProfile::check_feature_tree` becomes `check_features` over it.
- `xtask check-ship-features`: the rule for one build in any workspace (`--manifest-path`), so it
  runs on a game's own workspace; `xtask package` runs it before the packer.
- A fixture game workspace under `engine/xtask/tests/fixtures/ship_features` (not a member).

**API.** `euc_build::{ShipTree, check_shipped_features, forbidden_features, enablers,
is_test_only_feature, TEST_FEATURE_PREFIX, TEST_ONLY_FIXTURES}`;
`BuildProfile::check_features(&ShipTree, cargo_tree)`;
`cargo run -p xtask -- check-ship-features [--manifest-path <Cargo.toml>] -p <crate>...
[--features <a,b>] [--no-default-features] [--target <triple>|all]`.

**Steps.** Move the rule into `euc_build`; point `soak.rs` at it; write `ship.rs` with fixture-text
tests; switch `xtask build` to it; add the command and the `package` hook; the fixture workspace and
its tests; the docs.

**Settings.** None.

**Tests.** A fixture game crate that turns on a test-only feature is refused; one that does not
passes.

**Done when.** `cargo test -p euc_build -p xtask`; `cargo run -p xtask -- check-ship-features
--manifest-path xtask/tests/fixtures/ship_features/Cargo.toml -p fixture_game_test_net` fails
naming `fixture_game_test_net`; `cargo run -p xtask -- ci`.

**Review.** The rule lives in one place for the xtask checks; a game's own default feature and the
build's `--features` are caught, not only a dependency edge; the fixture has no game content and is
not a workspace member.

**Spec.** [build-system.md](../../modules/build-ops/build-system.md).

**Built (review).**
- **One rule.** `euc_build::is_test_only_feature` (`euc_build/src/test_features.rs`): a feature
  named `test-*`, or one of `TEST_ONLY_FIXTURES` (`determinism-fixture`, `cross-build-fixture`,
  `euc_ecs`'s, which predate the prefix). The prefix is the marker where a feature is declared, so a
  new engine or game crate is covered with nothing to register; it was already the convention
  every engine test feature follows, and a name is visible in `cargo tree` from any workspace,
  where `[package.metadata]` of a git dependency would need a second `cargo metadata` read per
  check. `check-test-hooks` (`xtask/src/soak.rs`) now reads it from `euc_build` instead of its own
  copy; its pin test still holds `euc_package::server_image`'s copy to it word for word.
- **The shipping rule, for any build.** `euc_build::check_shipped_features(&ShipTree, cargo_tree)`
  (`euc_build/src/ship.rs`) takes the build (manifest, crates, target, features) and a closure that
  runs `cargo`, so `euc_build` still runs nothing itself. It reads `cargo tree -e normal --prefix
  none -f "{p}|{f}"`, the features cargo turns on for each package, and refuses a dev-only
  (`DEV_ONLY_FEATURES`) or test-only feature on any crate listed with a path or named `euc_*` from
  any source (so an engine crate reached by git counts, and a registry crate's own `test-util`
  does not). Only when it finds one does it run the inverted feature graph of those crates
  (`-e normal,features -i name@version`), whose edges name what turned each on: a crate, a crate's
  own feature (`my_game/default`) or the build's `--features`.
- **BUILD-16's gap.** The plain feature graph BUILD-16 read never shows a feature the root crate's
  own features turn on, so a game with `default = ["euc_diagnostics/tools"]`, or a profile's
  `--features`, passed the shipping check. `BuildProfile::check_feature_tree` is now
  `check_features`, over the same rule, and catches both.
- **Where a game build is made.** `xtask build --profile <shipping>` (this workspace) applies it as
  before. `xtask check-ship-features` applies it to any workspace through `--manifest-path`, with
  `--locked` when the workspace has a `Cargo.lock`, and the target `all` by default, so a feature a
  game turns on for one platform is refused whatever it ships for. `xtask package --game <crate>`
  runs it on the packer's `--engine` workspace and `--features` before it starts `euc-package`; a
  server image (`--target`) is left to `euc_package::server_image`, which proves its own features
  (PKG-18). A game's own xtask or CI calls `euc_build::check_shipped_features` with its own runner,
  or runs the command from an engine checkout ([docs/games.md](../../../games.md)).
- **Tests.** `ship_features::tests::a_game_that_turns_on_a_test_only_feature_is_refused_by_name`
  (a dependency edge, the game's own `default`, and `--features`) and
  `a_game_with_no_test_only_feature_passes` run `cargo tree` on the fixture workspace
  `xtask/tests/fixtures/ship_features` (an engine-like crate with `test-net`, `test-crash-gate`,
  `determinism-fixture` and `render`, and three games; not a workspace member, no game content).
  `euc_build`: `every_dev_or_test_feature_of_an_engine_crate_is_found`,
  `a_refused_feature_names_what_turned_it_on`, `a_clean_build_runs_one_listing`,
  `the_listing_is_the_build_as_one_invocation`, `only_a_shipping_profile_runs_the_feature_check`,
  `the_prefix_and_the_fixtures_are_test_only`. xtask: `the_arguments_parse`,
  `packaging_a_game_checks_its_build_but_a_server_image_proves_its_own`.
- Provisional on: nothing (no dependencies).
- Still open:
  - The packer's own hook: `euc_package`'s `build_release` (`src/bin/euc-package.rs`) should call
    `euc_build::check_shipped_features` on the build it is about to make, so `euc-package package`
    run directly (not through `xtask package`) is checked too, and `server_image` should read
    `euc_build::is_test_only_feature` instead of its copy (then the pin test goes). That needs an
    `euc_package` → `euc_build` edge (both L5 tool crates, so a `peers` entry in `layers.ron`), so
    it is left to `euc_package`'s owner.
  - `euc_ecs`'s two fixtures could be renamed `test-*`, so `TEST_ONLY_FIXTURES` goes; left to the
    ECS owner.
  - Person check: `engine/layers.ron` is protected; the `euc_package` → `euc_build` peer edge
    above needs the architect's yes before the packer hook lands. This WP adds no edge.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-08): `reviews/done-sweep/batch36-ruling-a.md` § BUILD-24: MARK WITH FILING; record `reviews/done-sweep/BUILD-24.md`, on the full ci at 356e91b5 (`ci-logs/sweep2/main-356e91b5-ci.log`, "ci ok", with Miri, GPU tests on llvmpipe). `check-ship-features` fails naming `fixture_game_test_net` (`ci-logs/sweep2/extra-b36.log` L427 to L431). Filed PKG-29 (the packer's hook and `server_image` reading `is_test_only_feature`). Every dependency is `done`.

### BUILD-25 A peer edge joins two crates on one layer

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | XS | BUILD-05 | done |

**Goal.** Off the P3b → P4 gate. Filed by the BUILD-05 done ruling (`reviews/done-sweep/batch15-ruling-b.md` B2.2). `check_layers_with`
accepts an edge to a higher layer when it is listed in `peers` (the arm `(false, Some(edge))` at
`engine/xtask/src/layers.rs`:59), while `LayerMap::allows` refuses an upward edge whatever `peers`
says (`plan.rs`:266 to :270), so one map has two rules. Refuse a peer whose two crates are on
different layers, in one place (`LayerMap::load` or a `LayerMap::check`) that both readers use.

**Tests.** A map with a peer across two layers is refused by both readers.

**Spec.** [build-system.md](../../modules/build-ops/build-system.md) (layers).

**Built.** `LayerMap::check` refuses a peer edge whose two crates are on different layers, and `LayerMap::from_ron` (so `load`) applies it. xtask's `check_layers_with` reports the same error first and accepts a peer edge only between crates on one layer, so the arm that let a peer reach a higher layer is gone and both readers apply one rule. Test: `layers::tests::a_peer_across_two_layers_is_refused_by_both_readers`.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-02): `reviews/done-sweep/batch-m4-ruling.md` row BUILD-25; record `reviews/done-sweep/BUILD-25.md`, on the full ci with Miri at main 370b9143 (`ci-logs/p4w/main-370b9143-ci.log`). Every dependency is `done`.

### BUILD-26 No game content in the engine, checked by structure

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | S | — | done |

**Goal.** Off the P3b → P4 gate. Filed by the BUILD-03 done ruling (`reviews/done-sweep/batch15-ruling-b.md` B5.2). A title grep cannot
guard the engine without writing the titles into it, so an `xtask` check in `ci` refuses the shapes
game content arrives in, with no names: a workspace member or path dependency under `engine/crates`
whose package name does not start with `euc_` (fixture crates under a `fixtures/` folder are allowed
by path); any path under `engine/games/`, `games/` or `docs/game/`, and any `game.ron`; a file under
`engine/content/` that a content manifest does not list with its origin; and a binary asset file
(image, audio, font, model or archive extension) outside `engine/content/` and
`engine/licence_texts/`, unless an allowlist entry says why. Denylists of titles and content stay in
each game's own repository. Also replace the test value at `euc_package/src/manifest.rs`:568 with a
neutral name with a space.

**Tests.** Each refused shape, in a fixture tree, fails the check with its path.

**Spec.** [build-system.md](../../modules/build-ops/build-system.md); README rules 2 and 3.

**Built.** `xtask/src/content.rs`, run by `xtask check-deps` (the ci "layer check" step) as the content check over `git ls-files --cached --others --exclude-standard`, so an uncommitted file is caught too; outside a checkout it walks the tree, leaving out `.git` and `target`. It refuses, naming each path:
- a `Cargo.toml` under `engine/crates` whose `[package]` name does not start with `euc_`, unless a folder on its path is `fixtures`;
- any file under `engine/games/`, `games/` or `docs/game/`, and any file named `game.ron`;
- a file under `engine/content/` that [`engine/content/manifest.ron`](../../../../engine/content/manifest.ron) does not list with a non-empty origin (a path ending in `/` covers a folder), and a manifest entry that matches no file;
- a file with an image, audio, font, model or archive extension (case-insensitive) outside `engine/content/` and `engine/licence_texts/` that no entry of [`engine/asset-allowlist.ron`](../../../../engine/asset-allowlist.ron) (globs, `*` within a folder and `**` across) covers with a reason, and an entry with no reason or that matches nothing.

The manifest lists the Ubuntu font and its licence, the sample box, the locomotion graph and the sample world; the allowlist has the renderers' test goldens and `euc_io`'s version 1 package fixture. `euc_package/src/manifest.rs`'s bad-name test value is now `"sample name"`. Tests in `content.rs`, each on a fixture tree built in a temporary folder: a clean tree passes; a non-`euc_` crate fails and a fixture crate does not; each game folder and a `game.ron` fail; unlisted content, content listed with an empty origin and a stale entry fail; five binary assets in other places fail; an allowlist entry with no reason or no match fails; the glob rules; and the repository itself passes.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-02): `reviews/done-sweep/batch-m6-ruling.md` row BUILD-26; MARK WITH FILING, filed BUILD-38 (F1); record `reviews/done-sweep/BUILD-26.md`, on the full ci with Miri at main 370b9143 (`ci-logs/p4w/main-370b9143-ci.log`). Every dependency is `done`.

### BUILD-38 The content check reads the workspace's members

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | XS | BUILD-26 | done |

**Goal.** Filed by BUILD-26's done ruling (`reviews/done-sweep/batch-m6-ruling.md`, F1; the #679 review's BUILD-26 nit).
`xtask check-deps`'s content check reads only `Cargo.toml` files under `engine/crates/`. A
workspace member elsewhere, such as `engine/my_game`, whose package name does not start with
`euc_` is not refused. Read `members` and `exclude` from `engine/Cargo.toml` (or `cargo metadata
--no-deps --offline`, as BUILD-23's cross-check does). Apply the `euc_` rule to every member
outside a `fixtures` folder. When a tracked manifest has been deleted from the worktree, report
"deleted" rather than "cannot read".

**Tests.** A fixture workspace with a non-`euc_` member outside `engine/crates` fails, naming it;
the repository itself passes.

**Spec.** [build-system.md](../../modules/build-ops/build-system.md) (the content check).

**Built.** After the review's conditions (`reviews/p4m-pr975-review.md`, C1 to C6):
- `xtask/src/content.rs` `check_crates` checks every package manifest in the repository: every
  `Cargo.toml` in the tracked and untracked files, not only `engine/crates` or the workspace's
  members. A non-`euc_` package fails. This covers a member anywhere, a path dependency under
  the root, a vendored crate and a manifest at the repository root.
- Exemptions:
  - `fixtures/` folders;
  - the manifest paths in `NOT_ENGINE_CRATES`, each with a reason. Its one entry is
    `engine/xtask/Cargo.toml`, the workspace's task runner. It is matched by path, never by
    name. An entry whose manifest is gone, or whose package is named `euc_*`, fails as stale.
- Manifests are read with `toml_edit` (parse only), which was already in the lock through
  `proc-macro-crate` (MIT OR Apache-2.0). That makes literal, quoted, dotted and spaced keys
  and strings, `#` inside strings, and CRLF read as cargo reads them.
- The reader fails closed on everything else: a manifest that does not parse, a package table
  with no string `name`, or an `engine/Cargo.toml` with no `[workspace]`, no `members`, or a
  non-string entry.
- The workspace's `members` are read for one job: an explicit member whose manifest is not in
  the worktree is reported as "deleted" rather than "cannot read". A member listed in both
  `members` and `exclude` is refused, since an explicit member is built whatever `exclude`
  says.

**Tests.** `xtask` `content`, 18 tests. The new ones:
- `a_package_anywhere_in_the_repository_is_checked`: `engine/my_game`, a path-dependency
  shape, `engine/vendor/foo` and a root `Cargo.toml` are refused, and the refusal set is
  pinned.
- `xtask_passes_by_its_path_never_by_its_name` and `a_stale_not_engine_crates_entry_fails`
  (missing, and renamed `euc_`).
- `an_explicit_member_whose_manifest_was_deleted_is_reported_as_deleted` and
  `a_member_in_both_members_and_exclude_is_refused`.
- `the_workspace_reader_fails_closed`: an unclosed array, an unterminated string, a non-string
  entry, a non-array, no `members`, no `[workspace]`.
- `the_workspace_reader_reads_what_cargo_reads`: `"g#1"`, `[ workspace ]` with CRLF, a quoted
  key with a literal string, dotted `workspace.members`.
- `a_package_table_in_any_spelling_is_read_or_fails`: `[ package ]` with a trailing comment,
  dotted `package.name`, and a package table with no name.

`the_repository_passes` and `cargo run -p xtask -- check-deps` pass.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-11): `reviews/done-sweep/batch55-ruling.md` row 4: MARK; record `reviews/done-sweep/BUILD-38.md`; built in #975 (747f0561); on the full ci at 3efb8c25 (`ci-logs/p4m/main-3efb8c25-full-ci.log`, "lockfile" through "provenance check") and rustdoc through cargo deny at c274cdcb (`ci-logs/p4m/main-c274cdcb-tail-ci.log`, "ci ok"). Every dependency is `done`.

### BUILD-27 `ci ok` names a non-default pipeline

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | XS | PKG-02 | done |

**Goal.** Off the P3b → P4 gate. Filed by the PKG-02 done ruling (`reviews/done-sweep/batch16-ruling-c.md`, sign-offs). `xtask ci
--pipeline <file>` runs another pipeline but ends with the same `ci ok`, so a log's evidence is its
command and step list. Print `ci ok (pipeline <id>)` when the pipeline is not the default.

**Read first.** Module spec: "Done (CI graph as data, BUILD-08)", "Done (nightly pipeline, protected-file review)" and "Done (a missing tool fails ci, BUILD-19, done)". PKG-02's Done paragraph in [packaging-deployment.md](packaging-deployment.md) (the qa-lead acceptance of `ci --pipeline`). `engine/crates/build-ops/euc_build/src/ci.rs` (`CiPipeline`, `CiReport::ok_line`, `PRE_MERGE`, `NIGHTLY` and their tests), `engine/xtask/src/main.rs` (`fn ci`, which prints the last line), and the ids in `engine/ci/pre-merge.ron` (`ci.pre-merge`) and `engine/ci/nightly.ron` (`ci.nightly`). Everything that reads the last line: `CONTRIBUTING.md` ("ci ok (skipped: ...)"), `docs/agents.md`, `AGENTS.md` ("the last line says so"), and any script or test that matches `ci ok`.

**Change.** `euc_build`'s `ci.rs` only: the line is built where it is now, in `CiReport::ok_line`, from the report's own `pipeline` id. `xtask ci` keeps printing `report.ok_line()` unchanged. No pipeline file, setting or protected file changes.

**API.**

```rust
/// The default pipeline's id, `ci.pre-merge`: its run ends with a bare `ci ok`.
pub const PRE_MERGE_ID: &str;
impl CiReport {
    /// `ci ok`, `ci ok (pipeline <id>)`, `ci ok (skipped: ...)` or
    /// `ci ok (pipeline <id>; skipped: ...)`.
    pub fn ok_line(&self) -> String;
}
```

**Steps.**
1. Add `PRE_MERGE_ID` beside `PRE_MERGE`, and a test that `ci/pre-merge.ron`'s id is it.
2. In `ok_line`, name the pipeline when its id is not `PRE_MERGE_ID`, and put both notices in one parenthesis when both apply: `ci ok (pipeline ci.nightly; skipped: cargo deny, not installed)`.
3. Tests: the default pipeline still ends `ci ok`, with and without skips; the nightly pipeline as read from `ci/nightly.ron` ends with its id; both notices together.
4. Check that nothing that reads the line breaks, and say in `CONTRIBUTING.md` what a non-default run's line looks like.

**Tests.** A non-default pipeline's run ends with its id.

**Settings.** None.

**Done when.** `cargo test -p euc_build` and `cargo run -p xtask -- ci` pass, and the default pipeline's last line is still exactly `ci ok` when nothing is skipped.

**Review.** The default line is unchanged byte for byte; the pipeline is told apart by its id, not its file path; the two notices read as one parenthesis.

**Spec.** [build-system.md](../../modules/build-ops/build-system.md) (ci).

**Built.** `CiReport::ok_line` (`euc_build`'s `ci.rs`) names the pipeline when the report's id is not `euc_build::PRE_MERGE_ID` (`ci.pre-merge`, the id in `ci/pre-merge.ron`): `ci ok (pipeline ci.nightly)`. When steps were also skipped, both notices share one parenthesis, the pipeline first: `ci ok (pipeline ci.nightly; skipped: cargo deny, not installed)`. The default pipeline's line is unchanged: `ci ok`, or `ci ok (skipped: ...)`. `xtask ci` still prints `report.ok_line()`, so it needed no change. `CONTRIBUTING.md` shows the new line. Nothing in the repository parses the line: the only code that builds or matches it is `ok_line` and its tests; `CONTRIBUTING.md`, `AGENTS.md` and the review records quote it as prose, and `docs/agents.md` does not mention it. Tests: `euc_build`'s `ci::tests::a_non_default_pipeline_run_ends_with_its_id` (`ci/pre-merge.ron`'s id is `PRE_MERGE_ID` and its run ends `ci ok`; `ci/nightly.ron`'s run ends `ci ok (pipeline ci.nightly)`; a custom pipeline with two skips ends with both notices) and `the_ok_line_names_every_skipped_step` (now on the default id, so it pins the default line with and without skips).

Provisional on: the default pipeline being `ci.pre-merge`, the one `xtask ci` runs without `--pipeline`.

Choices:
- The pipeline is told apart by its id, not by the `--pipeline` path: the report already carries the id, `ok_line` stays a pure function of the report, and `ci/nightly.ron`, `./ci/nightly.ron` and an absolute path read the same. A copy of `pre-merge.ron` under another file name with the same id ends with a bare `ci ok`; it runs the same steps, so that is accurate.
- The id, not the file name, goes on the line: it is what `report.json` records as `pipeline`, so the log and the report agree.
- One parenthesis with `; `-separated notes rather than two parentheses, pipeline first, so a reader or a script splits on the first `(` and sees what ran before what was skipped.

Still open:
- None.

Person check:
- (Delegated, Decision Maker, 2026-12-08: decided, reviews/done-sweep/batch37-ruling.md P6.) That `ci ok (pipeline ci.nightly; skipped: ...)` reads well in a log; a script that looked for the exact line `ci ok` after a nightly run would now need to accept the suffix (none exists in this repository).

**Done.** Marked done by delegated review (Decision Maker, 2026-12-08): `reviews/done-sweep/batch37-ruling.md` row 1; record `reviews/done-sweep/BUILD-27.md`, on the full ci with Miri at main 356e91b5 (`ci-logs/sweep2/main-356e91b5-ci.log`, "ci ok", no skips). Every dependency is `done`.

### BUILD-28 A client crate never depends on a server crate

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | XS | — | done |

**Goal.** Filed by the PKG-13 addendum of the batch 6a plan ruling (`reviews/p4m-b6a-plan-ruling.md`). `sides.rs` refuses a `shared` or `server` crate that depends on a `client` crate, but nothing refuses a `client` crate that depends on a `server` crate, so `server` does not yet mean "never in a client". `euc_anticheat_server` is the first `server` crate. Refuse a normal dependency from a `client` crate on a `server` crate, naming both.

**Read first.** Module spec: "Done (crate sides and the server check)". `engine/xtask/src/sides.rs` (`side_errors`, `normal_deps`) and its tests; `engine/xtask/src/manifest.rs` (the dependency reader). Sides live in each crate's `[package.metadata.euc]`, not in `layers.ron`. `euc_anticheat_server/Cargo.toml` (the first `server` crate) and the crates that name it: `euc_package` (client, a dev-dependency) and `euc_verify_scenes` (tool).

**Change.** `engine/xtask/src/sides.rs` only. No manifest, `layers.ron` or crate outside xtask changes.

**API.** None public: two private functions in `sides.rs`.

```rust
fn client_server_errors(name: &str, text: &str, manifests: &BTreeMap<String, String>,
    sides: &BTreeMap<String, CrateSide>) -> Vec<String>;
fn server_through_tools(start: &str, manifests: &BTreeMap<String, String>,
    sides: &BTreeMap<String, CrateSide>) -> Option<Vec<String>>;
```

**Steps.**
1. In `side_errors`, refuse a normal dependency (`[dependencies]` and `[target.*.dependencies]`, optional ones included) from a `client` crate on a `server` crate, naming both.
2. Close the transitive paths over workspace edges: refuse a `shared` crate's normal dependency on a `server` crate (every client links a shared crate), and a `client` crate's path to a `server` crate through `tool` crates only, printing the path. A path through a `client` or `shared` crate is reported once, at that crate's own edge; a path through a `service` crate is already refused.
3. Leave dev and build dependencies out: a client's tests may start a server (`euc_package`'s do).
4. Tests: a fixture workspace on disk through `check_sides`, the edge rules in memory, and the real tree.

**Tests.** A fixture `client` crate depending on a `server` crate fails `check-deps`; a dev-dependency does not; the real tree passes.

**Settings.** None.

**Done when.** `cargo test -p xtask sides`, `cargo run -p xtask -- check-deps` and `cargo run -p xtask -- ci` pass.

**Review.** Every message names both crates (and the path); the real tree passes without changing any crate; no client crate's normal closure over workspace edges reaches a server crate.

**Spec.** [build-system.md](../../modules/build-ops/build-system.md) (crate sides).

**Built.** `check-deps`' side check (`xtask/src/sides.rs`) refuses:
- a `client` crate's normal dependency on a `server` crate: `euc_app is client but depends on euc_srv, which is server; a server crate is never in a client`;
- a `shared` crate's normal dependency on a `server` crate (`... every client links a shared crate, and a server crate is never in a client`);
- a `client` crate that reaches a `server` crate through `tool` crates only, with the path (`euc_app -> euc_cook -> euc_bake -> euc_srv`).

Dev and build dependencies are not checked. Tests: `sides::tests::a_client_crate_depending_on_a_server_crate_fails_check_deps` (a fixture workspace on disk through `check_sides`, the entry `check-deps` runs; the same edge as a dev-dependency passes), `client_or_shared_to_server_edge_is_rejected` (also: a path through a shared crate is reported once, at its edge; server, tool and a client's dev edges pass), `a_client_reaching_a_server_through_tool_crates_is_rejected`, and `workspace_crates_all_have_sides` (the real tree passes: `euc_package` names `euc_anticheat_server` only as a dev-dependency, `euc_verify_scenes` is a tool crate).

Provisional on: the PKG-13 addendum's meaning of `server` as "never in a client" (`reviews/p4m-b6a-plan-ruling.md`, Addendum: PKG-13, in the project's reviews).

Choices made here:
- **Transitive paths are closed, cheaply.** Before this, a `shared` crate could depend on a `server` crate (both are server-safe), so client → shared → server was open. Refusing shared → server at the edge closes it, since a shared crate is in every client by definition. The only other path that no direct edge catches is through `tool` crates (nothing refuses client → tool), so a client's tool-only path is walked and printed. With these, no path of workspace normal edges, optional ones included, leads from a client crate to a server crate: an external crate cannot depend on a workspace server crate, and each other hop is a refused edge of its own. None of these paths exist in the tree today.
- **On manifests, not the resolved graph.** Like the rest of the side check, it reads every normal dependency including optional ones, so a feature that is off still counts. `check-server` keeps the resolved, feature-aware walk for external packages.
- **Dev-dependencies pass**, as the WP says: they never reach a shipped binary, and `euc_package`'s integrity tests launch through `euc_anticheat_server`.

Still open:
- Whether a `client` crate may depend on a `tool` crate at all (nothing refuses it; a tool crate does not ship). Not in this WP.

Refusing shared → server: approved (delegated, 2026-12-08).
- `layers.ron` is unchanged.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-08): `reviews/done-sweep/batch45-ruling-b.md` BUILD-28; record `reviews/done-sweep/BUILD-28.md`.

### BUILD-29 The plan reads split work packages

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | XS | — | done |

**Goal.** Filed by the review of PR #704 (`reviews/anim20-pr704-review.md`). `xtask plan`'s `is_id` accepted only two-digit ids, so a WP split in parts with a letter suffix (ANIM-20a, ANIM-20b, ISO-07a to ISO-07c) was not a package: it had no status, its dependencies were never checked, and `plan --ready` never listed it. Accept an optional lowercase letter after the two digits.

**Tests.** A spec with ANIM-20a (done), ANIM-20b (todo, on ANIM-20a) and ANIM-08 parses all three, with 20b's status and dependency, and `ready` lists ANIM-20b.

**Spec.** [build-system.md](../../modules/build-ops/build-system.md) (plan).

**Built.** `is_id` in `xtask/src/plan.rs` takes two digits and an optional lowercase letter (`ISO-07c` yes; `ISO-07C`, `ISO-7a`, `ISO-07ab` no). `check-plan` now counts every split package: the split ones, which all pass its checks. ANIM-23 now depends on ANIM-20b. Tests: `plan::tests::a_split_work_package_has_a_status_and_dependencies` (fails with the old `is_id`) and `an_id_defined_twice_is_a_problem` (the duplicate check had no test; this id first collided with the BUILD-28 batch 6a filed).

**Done.** Marked done by delegated review (Decision Maker, 2026-12-02): `reviews/done-sweep/batch-m2-ruling.md` row BUILD-29; retro read in the ruling (#707 has no review on record); record `reviews/done-sweep/BUILD-29.md`, on the full ci with Miri at main 370b9143 (`ci-logs/p4w/main-370b9143-ci.log`). Every dependency is `done`.

### BUILD-30 `xtask web`: build a game for the browser

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4w | M | PLAT-24 | done |

**Goal.** One command turns a game crate into a folder a browser plays: `cargo run -p xtask -- web
--manifest-path <game>/Cargo.toml --out <dir>` builds the game for `wasm32-unknown-unknown` in
release, runs `wasm-bindgen --target web` at the exact version `Cargo.lock` pins, and writes
`index.html` (a full-page `<canvas id="euc-canvas">`, a loading line, the module import),
`game.js`, `game_bg.wasm` and the game's cooked `content.mpak` when it has one. `--serve` serves
the folder on `127.0.0.1` with the right MIME types (`application/wasm`) so a person opens it in
Chrome. P4w's plan: [web-play.md](../../web-play.md).

**Read first.** `docs/game-engine/web-play.md`; `engine/xtask/src/starter.rs` (how xtask builds a
game in its own repository); `euc_client/src/run.rs` and `web.rs` (what the page must hold).

**Change.** `engine/xtask/src/web.rs` (new), `engine/xtask/src/main.rs` (the subcommand),
`CONTRIBUTING.md` (installing `wasm-bindgen-cli`).

**Steps.**
1. Read the `wasm-bindgen` version from the game's `Cargo.lock` (else the engine's) and check
   `wasm-bindgen --version` matches it; on a mismatch or a missing binary, fail with the exact
   `cargo install wasm-bindgen-cli --version <v> --locked` line. xtask never installs it itself.
2. Build with `cargo build --release --target wasm32-unknown-unknown` for the game's `[[bin]]`
   (or `--bin`), then run `wasm-bindgen --target web --no-typescript --out-name game`.
3. Write `index.html` from a template in xtask; the page title is the game's name from its
   manifest. No external scripts or fonts.
4. Copy the game's cooked package when `--content <path>` names one (IO-16 reads it).
5. Print the sizes of the `.wasm`, the JS and the package.
6. `--serve [port]` runs a small std-only static server; it never binds a public address.

**Tests.** `web::tests::the_page_holds_the_canvas_and_imports_the_module`,
`web::tests::a_wasm_bindgen_version_mismatch_names_the_install_line`,
`web::tests::the_server_sends_wasm_as_application_wasm` (a loopback request).

**Settings.** none.

**Done when.** `cargo test -p xtask web`; the 2D starter built with `xtask web` loads in Chrome
(VER-31 automates that check).

**Review.** No network fetches from xtask; the server binds loopback only; the template has no
inline secrets or third-party URLs.

**Built (review).** `engine/xtask/src/web.rs` and the `web` subcommand. `cargo metadata` gives
the game's name, binary (`--bin`, else the only one, else the one named like the package) and
target folder; the `wasm-bindgen` version comes from the game's `Cargo.lock`, else the engine's,
and `wasm-bindgen --version` must match it or the run fails with the `cargo install
wasm-bindgen-cli --version <v> --locked` line. The page is a template in xtask with the game's
name escaped into the title, the canvas focused on load and the loading line replaced by the
error if the module fails to start. `--serve [port]` (default 8000) answers GET and HEAD on
`127.0.0.1` only, refuses any path that leaves the folder and sends `Cache-Control: no-store`.
Building libzstd for wasm32 needs `clang` on `PATH`; `CONTRIBUTING.md` says so and a failed build
names it. Tests: `web::tests::the_page_holds_the_canvas_and_imports_the_module`,
`a_wasm_bindgen_version_mismatch_names_the_install_line`, `the_server_sends_wasm_as_application_wasm`
(loopback), and `the_lock_names_the_wasm_bindgen_version`, `the_arguments_parse`,
`the_binary_is_picked_by_name_or_alone`, `requests_stay_inside_the_folder`. Run by hand on
Windows: the `2d_top_down` starter (at `new-game.ron`'s rev, patched onto this tree) built in
16 min from cold to `index.html` 0.8 KiB, `game.js` 160 KiB, `game_bg.wasm` 8.4 MiB; served by
`--serve` and opened in headless Chrome (SwiftShader), the module loaded and the game's `main` ran,
then stopped on "content folder … not found", the gap IO-16 fills. Provisional on: PLAT-24.

Still open:
- Person check (delegated, Decision Maker, 2026-11-28): carried to VER-23, reviews/done-sweep/batch30-ruling.md P1. Open a `--serve`d starter in desktop Chrome once IO-16 lands, and see it draw and
  walk.

**Done.** Marked done by delegated review (Decision Maker, 2026-11-28): `reviews/done-sweep/batch30-ruling.md` row 2; carry: the starter in desktop Chrome to VER-23 (P1); record `reviews/done-sweep/BUILD-30.md`, on the full ci at 48fbb704 (`ci-logs/done-sweep/main-ci-48fbb704.log`, every step through the determinism double run, and `ci-logs/done-sweep/main-ci-48fbb704-tail.log`, miri to cargo deny at the same head; together one full `xtask ci`, all passed, 0 skips) and the full ci at the marking PR's head, which the PR cites. Every dependency is `done`.

### BUILD-31 Browser builds link no TLS and pass the async-runtime check

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4w | S | BUILD-30 | done |

**Goal.** Two rulings assume the engine ships no web build: `deny.toml`'s `webpki-root-certs`
exception ("reached only through rustls-platform-verifier on wasm32, a target the engine does not
ship") and `check-server`'s exemption of wasm-only edges (BUILD-18 says the exemption narrows if
the engine ever ships a web build). P4w ships one, so: a browser build links no rustls, because
the page does TLS for `fetch` and WebTransport (as `online-services.md` already says for
`euc_online`); `xtask web` refuses, for wasm32, the client features that link TLS (`https`) and
says why; `xtask ci` checks a wasm32 build's `cargo tree` has no `rustls`,
`rustls-platform-verifier` or `webpki-root-certs` (`ring` stays allowed: TRAN-34's packet AEAD
needs it through `euc_tls` on wasm32); and the async-runtime check runs with `--filter-platform
wasm32-unknown-unknown` on the browser client. Today a wasm32 client with the default `https`
feature links `euc_tls`, `rustls-platform-verifier` and `webpki-root-certs`.

**Read first.** `engine/xtask/src/server.rs` (`Metadata`, `closure`, `check_async_runtime`,
`wasm_only_target`, `NO_ASYNC_RUNTIME`); `engine/xtask/src/web.rs` (`run`, `Game::read`);
`engine/xtask/src/main.rs` (`check_server`); `euc_client`'s, `euc_telemetry`'s and `euc_tls`'s
`Cargo.toml` (`https` turns on `euc_telemetry/https`, which asks `euc_tls` for `client`: rustls and
the platform verifier; `online` reaches `euc_tls` with `aead` only, so ring and no rustls on
wasm32); `engine/deny.toml` (the `webpki-root-certs` exception); `reviews/p3b-crates-tran04-decision.md`
on the project mount; [web-play.md](../../web-play.md) "Decisions it touches".

**Change.** `engine/xtask/src/server.rs` (additive: new constants and functions beside the
existing ones, nothing in `check_server`, `walk` or `active_edges` changes), `engine/xtask/src/web.rs`
(the refusal before the build), `engine/xtask/src/main.rs` (`check-server` runs the browser
checks too, so the existing ci step "server check" runs them; `engine/ci/pre-merge.ron` does not
change). The module spec's Implementation status and `progress.md` row 50.

**API.** xtask is not a library; these are its `server` module's items:

```rust
pub const WEB_TARGET: &str = "wasm32-unknown-unknown";
pub const NO_WEB_TLS: &[&str] = &["rustls", "rustls-platform-verifier", "webpki-root-certs"];
/// (crate, features asked for with no default features)
pub const WEB_BUILDS: &[(&str, &[&str])];
pub fn web_metadata(root: &Path) -> Result<Value, String>;
pub fn web_resolve(json: Value, dir: &Path) -> Result<Value, String>;
pub fn check_web(root: &Path) -> Result<usize, String>;
pub fn check_web_tls(json: &Value, builds: &[(&str, &[&str])]) -> Result<usize, String>;
pub fn check_web_async_runtime(json: &Value, builds: &[(&str, &[&str])], runtimes: &[&str]) -> Result<usize, String>;
pub fn check_web_game(json: &Value, game: &str) -> Result<(), String>;
```

**Steps.**
1. The browser's dependency tree is `cargo metadata --filter-platform wasm32-unknown-unknown`
   (`web_metadata`) with every dependency declaration whose `target` does not hold on wasm32
   removed (`web_resolve`). `--filter-platform` alone drops an edge only when no declaration of
   it holds: `euc_online` takes `euc_tls` with `client` under `cfg(not(target_family = "wasm"))`
   and as a dev-dependency, so the native declaration stays in the metadata and a walk over it
   finds rustls where a wasm32 build has none. `web_resolve` evaluates each declaration's
   `cfg(...)` (`all`, `any`, `not`, names and `name = "value"`) against `rustc --print cfg
   --target wasm32-unknown-unknown`, run where the toolchain file picks the compiler, as Cargo
   does; a triple holds only when it is the target, and a target that does not parse is kept.
   The existing feature walk (`Metadata::closure`) over the result is the wasm32 build's tree, as
   `cargo tree --target wasm32-unknown-unknown -e normal` prints it, with paths.
2. `WEB_BUILDS`: the 2D client (`euc_client` with no default features, what VER-31's fixture and
   the 2D starter ship) and the browser client with every default feature but `https` and `opus`
   (`world`, `online`; libopus has no wasm32 build, AUD-20). `check_web_tls` fails a build that
   reaches a `NO_WEB_TLS` package and `check_web_async_runtime` one that reaches a
   `NO_ASYNC_RUNTIME` package, each with the path. Neither skips wasm-only edges; the native
   async-runtime check keeps its exemption (it covers every native target), so wasm32 is checked
   exactly, on its own resolve. `wasm-bindgen-futures` is not in `NO_ASYNC_RUNTIME`; whether it
   counts is the Person check below.
3. `check_web(root)` reads `web_metadata` once and runs both; `xtask check-server` runs it after
   `check_server` and prints a line for it, so `xtask ci`'s "server check" step runs both checks.
4. `xtask web` reads the game's own workspace with `--filter-platform wasm32-unknown-unknown`
   and `web_resolve` before it builds and calls `check_web_game` on the game package with its default features (as
   `cargo build --bin` builds it). A game that reaches a `NO_WEB_TLS` package is refused with
   the path and why: the page does TLS for `fetch` and WebTransport, so turn off `euc_client`'s
   `https` feature, which is a default one (depend on `euc_client` with `default-features =
   false` and list the features the game uses). No build starts.
5. `ring` is not refused: TRAN-34's packet AEAD needs it through `euc_tls`'s `aead` on wasm32.
   `deny.toml` does not change; its exception is re-read by a person (below).

**Tests.** In `xtask` (`server::tests`):
- `a_browser_build_with_https_links_tls`: a fixture client whose `https` turns on telemetry's
  TLS client (`euc_telemetry` → `euc_tls` → `rustls`, `rustls-platform-verifier` →
  `webpki-root-certs`) fails `check_web_tls` with the path for each of the three, and passes
  without `https`; `ring` through `aead` passes.
- `the_browser_builds_link_no_tls_and_no_async_runtime`: on the real workspace's wasm32 metadata,
  `check_web` passes for `WEB_BUILDS`, and `check_web_tls` with `euc_client` and `https` fails
  naming `rustls`, `rustls-platform-verifier` and `webpki-root-certs` (the check is not vacuous on
  the filtered resolve).
- `a_browser_build_that_links_tokio_on_wasm32_is_refused`: a fixture client with a
  `cfg(target_arch = "wasm32")` edge to tokio passes the native `check_async_runtime` (the edge is
  wasm-only) and fails `check_web_async_runtime` with the path.
- `dependency_targets_hold_on_wasm32_as_cargo_decides`: triples and cfg expressions against
  wasm32's cfgs (`not(target_family = "wasm")`, `unix`, `windows` and emscripten do not hold;
  `target_arch = "wasm32"`, `any(unix, …)` with a wasm32 term and `not(target_os =
  "emscripten")` do; what does not parse is kept).
- `a_declaration_only_native_targets_ask_for_is_left_out_on_wasm32`: the `euc_online` shape
  above links rustls before `web_resolve`'s pruning and none after.
- `a_game_that_turns_https_on_is_refused_for_the_browser`: `check_web_game` refuses a fixture game
  that takes `euc_client` with its defaults (`https` on), naming the path, `https` and
  `default-features = false`, and passes one that turns defaults off; on the real workspace the
  fixture game `web_smoke_2d` passes.

**Settings.** none.

**Done when.** `cargo test -p xtask`; `cargo run -p xtask -- check-server` prints the browser
line; `cargo run -p xtask -- ci` runs both checks (in its "server check" step).

**Review.** No change to how the native checks walk (`walk`, `active_edges`, `check_server`);
`ring` is not refused; `deny.toml` is unchanged; the refusal in `xtask web` happens before any
build and names `https` and why.

**Built.** In `engine/xtask/src/server.rs`, added beside the native checks (none of
`check_server`, `walk`, `active_edges` or `Metadata` changed): `WEB_TARGET`, `NO_WEB_TLS`,
`WEB_BUILDS` (the 2D client, and the client with `world` and `online`), `web_metadata` and
`web_resolve` (a cfg evaluator over `rustc --print cfg --target wasm32-unknown-unknown`, which
`--filter-platform` alone needed: it kept `euc_online`'s native-only `euc_tls/client`
declaration, and the first run of the check reported rustls through `euc_online` that a wasm32
build does not link), `check_web`, `check_web_tls`, `check_web_async_runtime` and
`check_web_game`. `xtask check-server` runs `check_web` after the native checks and its line ends
"and 2 browser builds link no TLS and no async runtime on wasm32", so ci's "server check" step
runs both; `engine/ci/pre-merge.ron` is unchanged. `xtask web` resolves the game's workspace for
wasm32 before anything else and refuses a game that links TLS there with each path and the fix
(turn off `euc_client`'s default `https`). On today's tree the browser builds' wasm32 trees hold
`ring` (through `euc_online`'s transport AEAD) and `wasm-bindgen-futures` (through the web
backends of winit, wgpu and cpal), and neither TLS package nor any `NO_ASYNC_RUNTIME` crate. Tests:
`server::tests::a_browser_build_with_https_links_tls`,
`a_game_that_turns_https_on_is_refused_for_the_browser`,
`a_browser_build_that_links_tokio_on_wasm32_is_refused`,
`dependency_targets_hold_on_wasm32_as_cargo_decides`,
`a_declaration_only_native_targets_ask_for_is_left_out_on_wasm32` and
`the_browser_builds_link_no_tls_and_no_async_runtime` (the real workspace). Run on Windows:
`cargo test -p xtask` (every test passes but `starter::tests::a_starter_is_prepared_from_a_local_repository`
and `a_starter_that_cannot_be_fetched_fails_or_is_skipped`, which refuse the Windows temp path's
backslashes in `template_git` with or without this change), `cargo clippy -p xtask --all-targets
-- -D warnings`, `check-server`, `check-plan`, and `xtask web` on a scratch game that takes
`euc_client` with its defaults, refused before any build with the three paths through
`euc_telemetry -> euc_tls`. `xtask web --smoke` passed the new check on the fixture (the
release build started, which comes after it), but the run was cut short before the smoke
played, so the browser smoke itself was not run to the end on this branch. Not run: the full `cargo run -p xtask -- ci` (Windows cannot; the
coordinator runs it on Linux). Provisional on: BUILD-30, VER-31.

Still open:
- Person check (delegated, Decision Maker, 2026-12-08): decided by Ollie (the Answered line below), reviews/done-sweep/opencode-ruling.md Q1. Person check: record whether `wasm-bindgen-futures` counts as an async runtime for the rule
  that no client links one (the reviewer's view: it does not, since it only drives the page's own
  microtask queue), and re-read the `webpki-root-certs` exception now that a web build ships.
  The 2D client's wasm32 tree already links `wasm-bindgen-futures` through winit, wgpu and cpal, and
  RHI-33 adds it to `euc_client` directly; `NO_ASYNC_RUNTIME` does not list it.
  - Answered (Ollie, 2026-12-01, project chat cmsg_01LTfZgig7JEGHXLqUk7Vi14SF8CxuE35X4QVLfzrPD36S, item 3 "whatever is best", taking the recommendation): `wasm-bindgen-futures` does not count as an
    async runtime, and the `webpki-root-certs` exception stands. Marking BUILD-31 done is still a person's step. (Done by delegated review, opencode-ruling.md row 1.)

**Spec.** [build-system.md](../../modules/build-ops/build-system.md); [web-play.md](../../web-play.md)
("Decisions it touches").

**Done.** Marked done by delegated review (Decision Maker, 2026-12-08): `reviews/done-sweep/opencode-ruling.md` row 1, on the retro-review `reviews/retro-opencode-BUILD-31.md` of the opencode commit 6c0e73967 (no PR; listed in `reviews/direct-commits.ron`); on the full ci with Miri at main 356e91b5 (`ci-logs/sweep2/main-356e91b5-ci.log`, "ci ok", no skips; `engine/` unchanged at 6964c53d). Every dependency is `done`. Provisional BUILD-30 and VER-31 are `done`.

### BUILD-32 Every commit on main is reviewed or accounted for

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | S | — | done |

**Goal.** Filed by the batch 30 done ruling (`reviews/done-sweep/batch30-ruling.md` Q8 and F3). Eighteen commits reached main with
no PR (`Harness: opencode`), so they skipped `xtask ci`, the only gate, and their protected paths
lost their owners. `xtask check-provenance` reads `git log` from a recorded base. Every commit
must be one of:
- a PR merge or squash (a `(#N)` subject or a merge parent);
- a done-sweep marking commit;
- a commit listed in a checked-in `reviews/direct-commits.ron` with the retro-review that covers it.

The done-sweep record generator runs it and refuses to list a WP for marking whose building
commit fails it. It runs in `xtask ci` (a docs-only listing keeps it green). P3b on purpose: the
P3b → P4 gate is only as good as the guarantee that code passed it. Repository branch protection
for `main` is an owner action, not this WP's.

**Tests.** A fixture history with a bare commit fails; listing it with a review passes.

**Spec.** [build-system.md](../../modules/build-ops/build-system.md).

**Built.** `cargo run -p xtask -- check-provenance [--ref <ref>] [--wp <ID>]`
(`xtask/src/direct_commits.rs`) reads `git log --first-parent` of `origin/main` (or `HEAD` where
there is none) after the base recorded in the new `reviews/direct-commits.ron`, so a branch's own
commits are never read. Each commit is a pull request's (a merge parent or a subject ending
`(#N)`), a done-sweep marking commit (a subject starting `Done sweep` that changes only `docs/`,
`progress.md` and `reviews/`), or listed in the file with the retro-review that covers it;
anything else is bare and fails, and so does a listed commit that is not on the range. The base
is 670d157f, the parent of the first opencode commit; the 18 opencode commits and 625d3011 (a
done-sweep commit that changed `verify/baselines/reference/euc_weather.json`, approved as
batch27-ruling-C P24) are listed. Eleven name their retro-review; eight (BUILD-31, PLAT-25,
PLAT-27, MCP-34 and the four "Fix main" commits) have none yet, as `batch30-ruling.md` "For a
later batch" says, so they are listed with `review: None`: accounted for, so `xtask ci` passes,
and named in the report as waiting. `--wp <ID>` is the done-sweep record generator's question: it
finds the commits after the base whose subject or `Task:` trailer names the WP and fails when one
is bare or still waits for its retro-review, so `check-provenance --wp PLAT-25` fails today and
`--wp KERN-32` passes. On main at 370b914: 162 commits, 138 by pull request, 5 done-sweep, 11
listed and reviewed, 8 waiting, 0 bare. A new `provenance check` step in `engine/ci/pre-merge.ron`
after the build plan check runs it; it reads history, so a shallow clone must fetch back to the
base first (`CONTRIBUTING.md`). Tests in `direct_commits.rs`:
`a_bare_commit_fails_and_listing_it_with_a_review_passes` (a fixture history with a PR squash, a
merged branch, a done-sweep commit, a bare commit, then the bare commit listed waiting and listed
reviewed, a done-sweep commit that changes code, a stale entry and a base off the history),
`subjects_and_ids` and `the_repository_list_reads`; `the_pre_merge_pipeline_reads` names the new
step. The done-sweep record generator is a thread's procedure, not code in this repository: it
should run `check-provenance --wp <ID>` for each WP before listing it. Protected paths:
`engine/ci/pre-merge.ron` (qa-lead). Not done here: branch protection for `main` (an owner
action).

**Done.** Marked done by delegated review (Decision Maker, 2026-12-08): `reviews/done-sweep/batch38-ruling-b.md` R5, #916 (`eba85dd1`) read on main, with the qa-lead's `pre-merge.ron` approval (`reviews/pr916-review.md`, Addendum: qa-lead); provenance green at 356e91b5 (0 bare); record `reviews/done-sweep/BUILD-32.md`, on the full ci at 356e91b5 (`ci-logs/sweep2/main-356e91b5-ci.log`, "ci ok", with Miri, GPU tests on llvmpipe). It has no dependencies.

### BUILD-33 ci runs the wasm-only tests

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4w | S | KERN-32 | done |

**Goal.** Filed by the KERN-32 done ruling (`reviews/done-sweep/batch32-ruling.md` F1; `reviews/done-sweep/retro-KERN-32.md` N1). No
ci step compiles or runs `#[cfg(target_family = "wasm")]` test code today (KERN-32's
`a_browser_pool_has_no_workers`, and the wasm all-targets clippy that fails on `pie.rs`'s
`drop_non_drop`). Preferred: make the wasm-only tests `#[wasm_bindgen_test]` (dev-dependency
`wasm-bindgen-test` at the pinned wasm-bindgen 0.2.130) and add a ci step that runs them on
wasm32-unknown-unknown with the pinned `wasm-bindgen-test-runner` under node, plus
`cargo clippy --target wasm32-unknown-unknown --all-targets` for the crates a browser build links.
A wasm32-wasip1 run under node's WASI (what `extra-b32-ruler.log` part 1 did) is the fallback if
the runner cannot be installed. The step is skippable with `--allow-missing` like deny.

**Tests.** The step fails when a wasm-only test fails (a fixture), and the KERN-32 and MEM-18 wasm
tests run in it. It changes `pre-merge.ron`, a protected path: qa-lead approval at its review.

**Built.** The preferred route. `xtask wasm-test` (`xtask/src/wasm_test.rs`) runs
`cargo test --no-fail-fast --target wasm32-unknown-unknown --lib -p euc_kernel -p euc_memory`
with `wasm-bindgen-test-runner` as the target's runner (node), then checks the output: a failed
test, a binary that ran no tests ("no tests to run"), or a `REQUIRED` test (KERN-32's two and
MEM-18's five) that did not pass fails it. `wasm-bindgen-test` 0.3.80 (MIT OR Apache-2.0, the
release built for wasm-bindgen 0.2.130; it brings `minicov`, `cast` and `oorandom`) is a
wasm32-only dev-dependency of the two crates. `a_browser_pool_has_no_workers` is a
`#[wasm_bindgen_test]`; the six that also run natively take it under `cfg_attr` and stay `#[test]`
natively. `ci` checks node, the target and the runner's version before the step, like the browser
smoke, and `--allow-missing wasm-test` skips it. Two steps follow the browser smoke in
`pre-merge.ron` (protected): "clippy browser crates wasm32", clippy `--all-targets` on wasm32 over
21 of the 26 workspace crates the 2D client links on wasm32 (the other five, `euc_client`,
`euc_audio`, `euc_audio_codec`, `euc_asset_pipeline` and `euc_telemetry`, have dev-dependencies
that do not build for wasm32: Opus through cmake and getrandom 0.2 without `js`), and "wasm
tests". To make that clippy pass, test and example code that never compiled for wasm32 was
fixed, with no native change: the `drop_non_drop` sites (`pie.rs`'s test, `euc_agents`'
`plan.rs` and `tasks.rs`, `euc_io`'s `native_reads`) close by scope, `euc_io`'s overlay test and
`euc_platform`'s `raw_mouse_rate` example take `web_time::Instant`, and native-only tests are
`cfg`-gated (`euc_platform`'s storage and thread-clock tests and `missing_library_errors`,
`euc_renderer`'s three glTF preview tests). Fixture tests in `wasm_test::tests`: a passing run, a
failed test, a binary with no tests or a missing named test, and the runner's version check. A
deliberately broken `a_browser_pool_has_no_workers` failed the step (exit 1) and was reverted.

**Spec.** [build-system.md](../../modules/build-ops/build-system.md), KERN-32.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-08): `reviews/done-sweep/batch45-ruling-a.md` A5, #877 (`ed0a1d05`): C1 met (`ci-logs/p4w/pr877-ci-b8b36687.log`, both new steps, ci ok); merged tree 6048bdcb = the final head 6e1a15e8 (`pr877-targeted-6e1a15e8.log`); qa-lead and architect sign-offs at `reviews/p4w-pr877-review.md`; record `reviews/done-sweep/BUILD-33.md`, on the full ci at 356e91b5 (`ci-logs/sweep2/main-356e91b5-ci.log`, "ci ok", with Miri, GPU tests on llvmpipe; `engine/` unchanged to 6964c53d). Every dependency is `done`.

### BUILD-34 Every crate's tests build without default features, and CI keeps it so

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | S | — | done |

**Goal.** Filed from APIPE-41's Still open (#837). A game, a browser client, a dedicated server
and a shipped build checked by `check-ship-features` (BUILD-24) take engine crates without their
default features, but only `euc_asset_pipeline` and `euc_verify_harness` have a pre-merge step
that builds their tests that way. The other crates with a `default` list passed APIPE-41's sweep
by hand, and nothing keeps them passing: a test that needs a default feature can land in any of
them without saying so, and a new crate with defaults is never checked at all. One ci step
builds every such crate's tests without default features, found from `cargo metadata` so new
crates are covered with nothing to register, and runs them too unless a run is too slow to pay
twice. A crate whose trimmed build is deliberately unsupported is allow-listed with its reason,
and an entry that no longer applies fails the check, as VER-35's allow-list does.

**Read first.** The module spec's "CI graph as data" (BUILD-08), build profiles and BUILD-24
paragraphs; the Built paragraphs of APIPE-37 and APIPE-41 (asset-pipeline build spec), BUILD-24
(this file) and VER-35 (verification build spec); `engine/ci/pre-merge.ron` and
`euc_build/src/ci.rs` (`the_pre_merge_pipeline_reads`); `xtask/src/main.rs` (`ci`) and
`xtask/src/scratch_guard.rs` (VER-35's allow-list: an entry that matches nothing fails);
`xtask/src/server.rs` (`local_metadata`, `LEAN`, `WEB_LEAN`).

**Change.**
- `xtask/src/no_default.rs` (new): the crates with a non-empty `default` list from `cargo
  metadata --no-deps`, one `cargo test -p <crate> --no-default-features` per crate, with
  `--no-run` for the crates `--build-only` names; the allow-list `ALLOWED` (crate, reason); the
  verdict.
- `xtask/src/main.rs`: the `test-no-default` subcommand. `xtask/src/server.rs`: `local_metadata`
  is no longer test-only.
- `engine/ci/pre-merge.ron`: one step, `test without default features`, running `xtask
  test-no-default --build-only euc_audio`, in place of APIPE-41's `test no
  import` and `test harness without fixtures`. `test no mesh cook` and `test no mesh cook with
  opus` stay: they test feature sets between none and the defaults. `euc_build`'s
  `the_pre_merge_pipeline_reads` lists the step.
- Docs: this WP, the module spec's Implementation status, `progress.md`, APIPE-41's Still open.

**API.** None in a crate. `cargo run -p xtask -- test-no-default [--build-only <crate>[,<crate>...]]`.

**Steps.**
1. List the workspace crates with a `default` list and build each one's tests with
   `--no-default-features --no-run`; run them where cheap. Fix breakage in crates this WP may
   edit by gating tests on their features (APIPE-41's way, without weakening an assertion); list
   breakage in other owners' crates in `ALLOWED` with "owner to fix".
2. The subcommand, with unit tests over a fixture metadata document.
3. The ci step, timed against the two steps it replaces and against the whole run.
4. The docs.

**Tests.** In `xtask/src/no_default.rs`: `only_crates_with_a_default_list_are_checked`,
`each_crate_is_its_own_invocation_built_or_run`, `a_failing_crate_fails_the_check_by_name`,
`an_allowed_crate_may_fail_but_not_pass`,
`an_entry_or_build_only_naming_no_crate_with_defaults_is_refused`,
`the_arguments_parse`, `every_entry_has_a_reason`, `the_workspace_plan_reads`. `euc_build`'s
`the_pre_merge_pipeline_reads` names the new step.

**Settings.** None.

**Done when.**
- `cargo test -p xtask no_default` and `cargo test -p euc_build the_pre_merge_pipeline_reads`
- `cargo run -p xtask -- test-no-default --build-only euc_audio`
- `cargo run -p xtask -- ci`

**Review.**
- The crates come from `cargo metadata`, not a list: a new crate with defaults is checked.
- One invocation per crate, so dev-dependencies of one crate cannot turn another's defaults back
  on.
- The two folded steps' behaviour is kept or strengthened (same crates, same features, every test
  target run).
- An allow-list entry that no longer applies fails the check.
- The ci change is a person check (`engine/ci` is a protected area, owner qa-lead).

**Spec.** [build-system.md](../../modules/build-ops/build-system.md) (CI graph as data).

**Built.** As the Change list says.
- Provisional on: nothing (no dependencies). It builds on APIPE-41 (done), whose two
  no-default-features steps it folds in.
- **Sweep.** The workspace crates with a `default` list are `euc_asset_pipeline`, `euc_audio`,
  `euc_audio_codec`, `euc_client`, `euc_input`, `euc_nav_build`, `euc_package`, `euc_platform`,
  `euc_telemetry`, `euc_tls` and `euc_verify_harness`. Each one's tests build and pass with
  `--no-default-features`, each crate on its own, so nothing needed fixing and no crate is in
  another owner's area: the allow-list starts empty.
- **Crates from `cargo metadata`.** `xtask test-no-default` reads `cargo metadata --no-deps
  --offline` and takes every member whose `default` list is not empty, so a new crate with
  defaults is checked with nothing to register; an empty `default = []` has nothing to trim and
  is skipped.
- **One invocation per crate.** Testing crates together unifies their features through
  dev-dependencies (APIPE-41's finding), which would hide exactly this breakage; one
  invocation per crate costs a feature resolve each but shares every dependency built with the
  same features. The check runs every crate before its verdict, so one run lists every broken
  crate, not only the first.
- **Run, not only built.** A test can compile without a default feature and still need it at
  run time, so each crate's tests are run (doc tests too) unless `--build-only` names it. Only
  `euc_audio` is build-only: its `streaming` stream soak takes about 80 s here, and its
  dev-dependencies turn Opus back on, so the run would repeat what `test` already ran. Every
  other crate's run took under 20 s (`euc_platform`'s 14 s the longest).
- **APIPE-41's steps.** `test no import` (`euc_asset_pipeline --no-default-features --tests`)
  and `test harness without fixtures` are folded in: the same crates and features, now with the
  pipeline's doc tests too, so the behaviour is the same or stronger. `test no mesh cook` and
  `test no mesh cook with opus` stay, since they test feature sets between none and the defaults,
  which this check does not choose.
- **Allow-list.** `ALLOWED` in `xtask/src/no_default.rs`, (crate, reason). An allow-listed crate
  is still built: if it passes, or names no crate with defaults, the check fails and says to
  remove the entry, as VER-35's does. A failing crate not on the list fails the check with the
  Cargo command to reproduce it.
- **Time.** On 4 cores, dependencies warm from a previous run: the new step 83 s against 17 s for
  the two steps it replaces, about 66 s more per ci run.
  In a full `xtask ci` from a clean target it took 107 s, after the `test` step's 92 minutes
  (the two steps it replaces took about 17 s), so it adds about 1.5 minutes to a two-hour run.
- Still open:
  - (Delegated, Decision Maker, 2026-12-08: approved as qa-lead, the new step a superset of the two it replaces, batch45-ruling-a A6.) Person check: `engine/ci/pre-merge.ron` (protected, owner qa-lead): `test no import` and
    `test harness without fixtures` are replaced by `test without default features`
    (`xtask test-no-default --build-only euc_audio`).
  - Only `--no-default-features` is checked, not each feature on its own (`cargo hack
    --each-feature` style); a crate whose features combine badly is still caught only by its own
    steps.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-08): `reviews/done-sweep/batch45-ruling-a.md` A6, #852 (`77fcd397`) retro read on main; the step approved (qa-lead, delegated); `test-no-default` run in `ci-logs/sweep2/extra-b45.log` L151–1582; record `reviews/done-sweep/BUILD-34.md`, on the full ci at 356e91b5 (`ci-logs/sweep2/main-356e91b5-ci.log`, "ci ok", with Miri, GPU tests on llvmpipe; `engine/` unchanged to 6964c53d). It has no dependencies.

### BUILD-35 Remote compile cache and shared snapshots

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | L | BUILD-10 | todo |

**Scope.** Split from BUILD-10. A cache shared across machines: sccache's remote backend for
agents on many hosts and cook workers, configured only from the environment
(`EUCALYPTUS_SCCACHE_ENDPOINT` and the backend's own variables; no secret in the repository), and
BUILD-10's snapshots pushed to and fetched from an object store by key, with the same refusal of
a key mismatch. Read APIPE-22's object-store client first and reuse it rather than adding a second
HTTP client. The gate from task slicing step 8: a second machine restores a snapshot and
incremental-builds within budget.

Snapshots shared across machines need the system C toolchain in the key: `cc --version` and `cmake --version`, or the host image id. Cargo does not fingerprint the compiler `PATH` finds, so a local snapshot can ignore it and a shared one cannot (`retro-b34-prs.md` N2; batch34-ruling.md D3).

**Spec.** Task slicing step 8; [Evolution path](../../modules/build-ops/build-system.md#evolution-path) v2.

### BUILD-36 ci runs rustdoc and the fuzz workspace's clippy

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | S | BUILD-08 | done |

**Goal.** Filed from the VOX-08b review (`reviews/p4m-b16b-pr859-review.md` S5). rustdoc with
`-D warnings` and the fuzz workspace's clippy fail on main, and `xtask ci` runs neither, so both
regress unseen. Fix the failures and add both to ci.

Both failures, confirmed on main c8bd78c8 with Rust 1.99:
- **rustdoc.** `RUSTDOCFLAGS="-D warnings" cargo doc --no-deps --workspace --keep-going` fails in
  36 crates, about 65 errors, almost all broken or private intra-doc links, plus one
  `bench` that is both a module and an attribute macro
  (`euc_verify_harness/src/lib.rs:6`). The two the review named are in `euc_reflect`:
  `src/loc.rs:28` (a public doc links to the private `self`) and `src/settings.rs:12` (`files`
  is unresolved). The second one shows only with `-p euc_reflect`, because the workspace build
  turns on `project-files`. The other files are:
  - ai-tooling: `euc_agent_surface/src/{audit,session}.rs`, `euc_agents/src/workspace.rs`,
    `euc_engine_mcp/src/{lib,process}.rs`, `euc_verify/src/determinism.rs`,
    `euc_verify_bots/src/explorer.rs`, `euc_verify_harness/src/lib.rs`,
    `euc_verify_scenes/src/process.rs`;
  - assets: `euc_asset_pipeline/src/{impostor_cook,lib,mesh,obj_import}.rs`,
    `euc_ddc/src/cache.rs`, `euc_ddc_remote/src/lib.rs`;
  - audio: `euc_audio/src/engine.rs`;
  - build-ops: `euc_build/src/ci.rs`, `euc_telemetry/src/{crash,upload}.rs`;
  - core: `euc_client/src/input.rs`, `euc_kernel/src/scope.rs`, `euc_memory/src/arena.rs`,
    `euc_platform/src/{input,page}.rs`;
  - gameplay: `euc_gameplay_camera/src/{lib,view}.rs`, `euc_script/src/plugin.rs`,
    `euc_ui_core/src/{field,hud_data}.rs`;
  - networking: `euc_netcode/src/{interp,reconcile,report}.rs`, `euc_online/src/lib.rs`,
    `euc_online_svc/src/fleet.rs`, `euc_replication/src/server.rs`,
    `euc_transport/src/{server_io,stats}.rs`;
  - rendering: `euc_env_render/src/clouds.rs`, `euc_iso/src/gpu/instances.rs`,
    `euc_lighting/src/probe_pages.rs`, `euc_materials/src/{graph,runtime,shader}.rs`,
    `euc_renderer/src/{forward_light,translucency}.rs`, `euc_rhi/src/command.rs`,
    `euc_vfx/src/impact.rs`;
  - world: `euc_procgen_bake/src/lib.rs`, `euc_terrain_cook/src/{forest,roads}.rs`,
    `euc_world_cook/src/hlod_cache.rs`.
- **The fuzz workspace's clippy.** The pinned nightly in `engine/fuzz/rust-toolchain.toml`
  has no clippy component, so it runs from `engine/` with the engine's toolchain:
  `cargo clippy --manifest-path fuzz/Cargo.toml --all-targets -- -D warnings`. It fails on two
  lints in `euc_replication`'s test fixtures, which `engine/fuzz/src/lib.rs` compiles by path:
  - `crates/networking/euc_replication/tests/common/raw.rs:27`: `new_without_default` on
    `RawServer`;
  - `crates/networking/euc_replication/tests/common/mod.rs:606`: `should_implement_trait`, a
    method named `next`.

**Steps.**
- Fix every rustdoc failure in place: fix or drop the link, or write the private name as code.
  Allow no lint, and change no public API.
- Fix the two clippy lints in the fixtures without changing what the replication tests and the
  fuzz seeds do. The seeds must stay byte-identical.
- Add two steps to `engine/ci/pre-merge.ron`:
  - `rustdoc`: `cargo doc --no-deps --workspace` with `RUSTDOCFLAGS=-D warnings`, and the same
    for `-p euc_reflect` alone, or a per-crate form that catches feature-gated links;
  - `fuzz clippy`: the command above.

  A third step, `voxel net clippy, feature off`, is no longer needed: VOX-08e removed
  `euc_voxel_net`'s `unfinished-sync` feature and its dev-dependency on itself, so the workspace
  clippy lints the build a game or dedicated server gets (`reviews/p4m-b16d-pr864-review.md` C3,
  `reviews/p4m-b17-vox08e-plan-ruling.md` E7).

  If `CiStep::Cargo` cannot set an environment variable, the rustdoc step is an `xtask` step.

**Tests.** Both new steps pass on the branch. Each fails on a fixture: a broken intra-doc link in a
scratch crate, and a lint in the fuzz library. `xtask ci` lists both steps in its report.
`engine/ci/pre-merge.ron` is a protected path: qa-lead approves it at review.

**Spec.** [build-system.md](../../modules/build-ops/build-system.md); BUILD-08 (the pipeline as
data); RHI-20 and REPL-28 (the fuzz workspace).

**Built.** Every rustdoc failure is fixed in place, with no lint allowed and no public API
changed: links to private items and links that did not resolve became code (`` `NAME` ``), or
were pointed at the item (`AudioEngine::set_mix_settings`); the four names that are two kinds of
item (`bench`, `reference`, `crate::compile`, `format`) link with `mod@`; the explicit targets
rustdoc called redundant were dropped; and `hlod_cache.rs`'s `[32]` is escaped. Main at
370b914 had about 75 errors, a few more than the 65 counted at c8bd78c8. The fuzz
fixtures: `RawServer` gets `Default` (it calls `new`), and the fixtures' `Rng::next` is
`Rng::next_u64`, with its 20 callers in the replication tests renamed; neither changes a value
or a seed. Two new ci steps after the provenance check, both `Xtask` steps since
`CiStep::Cargo` cannot set an environment variable (`xtask/src/doc_lint.rs`): `rustdoc` (`xtask
rustdoc`: `cargo doc --no-deps --workspace` with `RUSTDOCFLAGS=-D warnings`, then each crate of
`DOCUMENTED_ALONE`, now `euc_reflect`, with `-p`) and `fuzz clippy` (`xtask fuzz-clippy`:
`cargo clippy --manifest-path fuzz/Cargo.toml --all-targets -- -D warnings` from `engine/`).
Both pass on the branch. Tests: `rustdoc_fails_on_a_broken_intra_doc_link` and
`fuzz_clippy_fails_on_a_lint` (scratch one-crate workspaces, each failing first and passing once
fixed), `the_manifest_argument`, and `the_pre_merge_pipeline_reads` names both steps. Protected
path: `engine/ci/pre-merge.ron` (qa-lead), approved in `reviews/pr916-review.md` (Addendum:
qa-lead). Coverage limit: rustdoc runs for the host target only and `DOCUMENTED_ALONE` is a fixed
list, so `cfg(windows)` and `wasm32` docs (PLAT-21's Windows module among them) are not
link-checked. The fuzz workspace's lock is not committed, so the fuzz step can drift (BUILD-39).

**Done.** Marked done by delegated review (Decision Maker, 2026-12-08): `reviews/done-sweep/batch38-ruling-b.md` R6, #916 (`eba85dd1`) read on main, with the qa-lead's approval of both steps; BUILD-39 filed for the fuzz lock; record `reviews/done-sweep/BUILD-36.md`, on the full ci at 356e91b5 (`ci-logs/sweep2/main-356e91b5-ci.log`, "ci ok", with Miri, GPU tests on llvmpipe). Every dependency is `done`.

### BUILD-37 ci runs every test target that needs a feature

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | XS | TELE-23 | done |

**Goal.** Filed by the TELE-23 done ruling (`reviews/done-sweep/batch34-ruling.md` F1, Q7). "test telemetry net"
(`engine/ci/pre-merge.ron`:73) runs `cargo test -p euc_telemetry --features net --test net_adapters`,
so `tests/net_host.rs` (TELE-23's, `required-features = ["net"]`) is compiled by "clippy telemetry
net" but never run. The P4m sweep found the same gap through DIAG-10's record (`reviews/done-sweep/batch-m5-ruling.md` F2, which also names `a_link_that_vanishes_without_an_event_is_let_go`); this WP is that filing. Make the step run every test target of the crate with the feature (`--tests`),
or add `--test net_host`. Add an `xtask` check, beside the test-hooks or no-default checks, that
fails when a `[[test]]` target with `required-features` is run by no step of `pre-merge.ron`; it
allows bins and examples.

**Tests.** The step's run includes `net_host`'s 4 tests; the check fails on a fixture workspace with
an unrun feature-gated test and passes once a step names it. `engine/ci` is a qa-lead path: the
qa-lead approves the step change at the WP's review.

**Spec.** [build-system.md](../../modules/build-ops/build-system.md), TELE-23.

**Built.**
- `ci/pre-merge.ron`: "test telemetry net" runs `cargo test -p euc_telemetry --features net
  --tests`, every test target with the feature: `net_adapters` (3), `net_host` (4) and the
  rest.
- `xtask check-feature-tests` (`xtask/src/feature_tests.rs`), a pre-merge step after the
  test-hooks check ("feature-gated tests check"). From `cargo metadata --no-deps` it lists every
  `[[test]]` target with `required-features` (bins and examples are not counted). It fails,
  naming each, when no `Cargo(["test", ...])` step runs it. A step runs a target when it
  selects the package (`-p`, or the whole workspace), selects the target (no target flag,
  `--tests`, `--all-targets` or `--test <name>`; a `test = false` target only by name), and
  turns on every required feature as cargo's resolver 2 unifies them. With no `-p`, a step
  tests the workspace's default members (`--workspace`, every member). The selected packages'
  defaults and `--features` (bare with one `-p`, `package/feature`, or `--all-features`) count.
  So does what each member the step builds asks of other members, through its dependencies and
  its feature lists (`dep:x`, `x/f`, `x?/f`, an optional dependency's implicit feature), to a
  fixed point. Dev-dependencies count only for a selected package. Build-dependencies never
  count. A platform-specific dependency counts only when its cfg holds on every ci host
  (`NATIVE_CFGS`: `not(target_arch = "wasm32")`, `not(target_family = "wasm")`).
- It fails closed (the qa-lead review's C1 and C2, `reviews/p4m-pr974-review.md`). A step with
  an argument it does not model counts for nothing, and the failure names the step and the
  argument: `--no-run`, `--exclude`, anything after `--`, `--flag=value` and `-pNAME`,
  `--manifest-path`, `--target`, `--workspace` with `-p`, and any other. So does a plain step
  when the metadata names no default members. Its other limits err toward a false failure:
  bare `--features` with several `-p`, a `pkg/feat` for a package the step does not select, a
  `dep/feat` in `required-features`, `-p` globs, and tests that Xtask steps run.
- On today's repository it passes over 27 targets. Each also shows as `Running tests/<name>.rs`
  in the full ci log at 6f79fec0 (`ci-logs/p4m/a21-6f79fec0-ci.log`), except PKG-29's
  `ship_features`, which merged after that run.
- `net_host` was in fact already run by the workspace "test" step. `euc_client`'s
  dev-dependency on `euc_telemetry` with `server_host` (which turns on `net`; since KERN-38 the
  host is `euc_server`, which turns on telemetry's `net`) unifies the
  feature on, and that log runs `tests/net_host.rs`. The step change makes the run explicit
  rather than an accident of another crate's dev-dependencies.

**Tests.** `xtask` `feature_tests`, 11 tests over fixture workspaces:
- `an_unrun_gated_test_fails_and_passes_once_a_step_names_it`: `net_host` and `wired` fail
  until a `--tests` step names the feature.
- `a_whole_workspace_run_counts_what_other_members_ask_for` and
  `a_plain_run_tests_the_default_members_only`.
- `steps_that_select_other_targets_or_packages_do_not_count`: clippy, `--lib`, another package,
  a feature qualified for another package, a bare feature with two `-p`. Qualified features,
  `--all-features` and a feature's closure count.
- `a_step_with_an_argument_the_check_does_not_model_counts_for_nothing`: each argument above.
- `platform_specific_and_build_dependencies_unify_only_as_cargo_does` and
  `a_test_false_target_runs_only_by_name`.
- `a_dev_dependency_counts_only_for_a_selected_package`;
  `an_optional_dependency_is_turned_on_by_dep_strong_and_implicit_features_not_weak` (through a
  rename); `no_default_features_and_a_dependency_without_defaults`;
  `features_reach_a_fixed_point_over_two_hops`.

Each guard is pinned. Mutating any one of these fails a test: the dev-dependency skip, the
optional check, `--no-default-features`, a dependency's `default-features`, the
build-dependency skip, the platform cfg filter, `test = false`, the unknown-argument refusal,
the weak feature, the default members, and the one-`-p` rule for bare features.

`euc_build`'s `the_pre_merge_pipeline_reads` lists the new step.
`cargo test -p euc_telemetry --features net --tests` runs `net_host`'s 4 tests.

**Done.** Marked done by delegated review (Decision Maker, 2026-12-11): `reviews/done-sweep/batch55-ruling.md` row 5: MARK; record `reviews/done-sweep/BUILD-37.md`; built in #974 (bb7b69fc); on the full ci at 3efb8c25 (`ci-logs/p4m/main-3efb8c25-full-ci.log`, "lockfile" through "provenance check") and rustdoc through cargo deny at c274cdcb (`ci-logs/p4m/main-c274cdcb-tail-ci.log`, "ci ok"). Every dependency is `done`.

### BUILD-39 The fuzz workspace builds from a committed lock

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3b | XS | BUILD-36 | todo |

**Goal.** Filed by the #916 review (`reviews/pr916-review.md`, Addendum: qa-lead, F1).
`engine/fuzz/Cargo.lock` is not committed (`engine/fuzz/.gitignore`, under BUILD-17's rule), so
the `fuzz clippy` step resolves registry crates from whatever lock the machine has, or freshly
from crates.io in a new clone. A later semver-compatible release can fail it on a tree that did
not change. The failure is loud and names the crate, so this is a drift risk, not a silent one.

**Steps.**
1. Commit `engine/fuzz/Cargo.lock`: drop it from `engine/fuzz/.gitignore` and amend BUILD-17's
   "only the workspace's own lock" rule for this one dev-only workspace. The agent-orchestration
   plan validator already treats `engine/fuzz/Cargo.lock` as a lock root.
2. `xtask fuzz-clippy` passes `--locked`.
3. Extend `check-lockfile`, or the fuzz step, to refuse a fuzz lock that disagrees with
   `engine/Cargo.lock` on a crate both use.
4. A change to `pre-merge.ron` or to the lock rule needs qa-lead approval at its review.

Until it lands: if `fuzz clippy` fails on a dependency the tree did not change, rerun it after
`cargo update --manifest-path fuzz/Cargo.toml --precise` back to the last good version, and
record the failure here.

**Tests.** A fixture workspace with no lock fails `fuzz_clippy` under `--locked`.

**Done when.** The lock is committed, the step runs `--locked`, the agreement check refuses a
disagreeing fixture, and `cargo run -p xtask -- ci` passes.

**Spec.** [build-system.md](../../modules/build-ops/build-system.md) (the ci steps), BUILD-17,
BUILD-36.

### BUILD-40 ci needs the Khronos validation layer where it needs a GPU

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | XS | — | done |

**Goal.** Filed by the batch 38 ruling (`reviews/done-sweep/batch38-ruling-a.md`, RHI-10a). The
full ci at 356e91b5 printed "validation layer not installed" (L12200): the Vulkan backend's
suite, whose Built texts (RHI-10a to RHI-10c) and `unsafe` allowance rest on the Khronos layer
being on and clean, ran without it on the gate host. Miri cannot run foreign calls, so the layer
is the only automatic check of Vulkan valid usage.

**Scope.** `CONTRIBUTING.md`'s Linux packages gain `vulkan-validationlayers`. Where `xtask ci`
sets `EUC_REQUIRE_GPU=1` because a Vulkan driver is installed, it also requires
`VK_LAYER_KHRONOS_validation` to be listed by the loader, and fails naming the package unless
`--allow-missing vk-validation` is passed, which the last line reports as `--allow-missing deny`
does.

**Tests.** An `xtask` unit test of the decision: driver and layer present, driver without the
layer (refused, and allowed with the flag), no driver (not required).

**Done when.** `cargo run -p xtask -- ci` on a host with the package prints "Vulkan CTS runs on …,
validation layer on" and ends `ci ok`.

**Built.** `xtask/src/gpu.rs`: where `xtask ci` sets `EUC_REQUIRE_GPU=1` itself because a Vulkan
driver is installed, `validation` needs `VK_LAYER_KHRONOS_validation` in the loader's explicit
layer folders (`VK_LAYER_PATH`, `VK_ADD_LAYER_PATH`, the user's data folder, then the system
folders), and ci stops before its first step naming `vulkan-validationlayers`, unless
`--allow-missing vk-validation`, which `CiReport::skipped_checks` names on the last line.
CONTRIBUTING lists the package. Unit tests of the decision in `gpu.rs`. Built in #990
(`e6254bda2`).

Still open: a caller that sets `EUC_REQUIRE_GPU=1` itself (every gate run on file) is not
required to have the layer; filed as BUILD-44 (sweep-all-a1-ruling row 7, as BUILD-43 there).

**Done.** Marked done by delegated review (Decision Maker, 2026-12-11): `reviews/done-sweep/sweep-all-a1-ruling.md` row 7: MARK WITH FILING (BUILD-44; BUILD-43 in the ruling, renumbered); built in #990 (`e6254bda2`); retro read in the ruling; the Vulkan CTS line ending `validation layer on` in `ci-logs/p4m/b19-cd1860b3-full-ci.log`; on the full ci at `cd1860b3d` (main `d8f65f61f` with #1033; `ci-logs/p4m/b19-cd1860b3-full-ci.log`, "ci ok"). It has no dependency.

### BUILD-41 `xtask ci --restamp`: rule (d) as a command

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | L | BUILD-46 | todo |

**Goal.** Filed from `reviews/stale-gate-rule-ruling.md` (scaling path (i), (d) v2's last
paragraph and (d) v3), through `reviews/done-sweep/batch55-ruling.md`. Rule (d) lets a PR whose stamped
gate ran on main M0 merge at M1 after a fast check and the tests of I, the crates both changes
reach; today I and the clause-2 tests are computed by hand.

**Scope.** `cargo run -p xtask -- ci --restamp <M0>` at the merged head H′:
- clause 1: the merge of M1 is clean and no file in the PR's diff changed in M0..M1, except
  docs and progress.md hunks under rule (c);
- clause 2 as (d) v3 states it, mechanically. A path belongs to the deepest member whose folder
  holds it at H′ (so `xtask/fixtures/*` are their own crates). Refused ("full targeted
  re-gate"): the runner, which is `fn ci` and every `main.rs` item it reaches by name (computed
  from the source at M0 and M1), `affected.rs`, `target_guard.rs`, and euc_build's `ci.rs` and
  `resume.rs`, except hunks wholly inside a `#[cfg(test)]` item, which count as that crate's
  tests; `deny.toml`, the toolchain, `.cargo/` and every unlisted path outside a crate.
  Allowed with their tests:
  - the root `Cargo.toml` as parsed TOML: members only added, each a new crate (no
    `Cargo.toml` at M0); `[workspace.dependencies]` only gaining keys, each a path entry
    (`path`/`default-features`/`features`, path among the new members, key = package name)
    or an external key under an unchanged third-party lock; everything else equal once those
    are removed;
  - `Cargo.lock` compared with every member entry removed, with each changed member's own
    manifest changed (a new member's manifest is new);
  - `layers.ron`: any change that parses (check-deps at H′; xtask reached);
  - `ci/pre-merge.ron`'s step diff, with each added or changed step run in full (not narrowed
    to I) under the gate's `--allow-missing` set;
  - `ci/code-pins/`, `ci/det-math/`, `ci/web-storage-*.ron`, `ci/profiles.ron` and
    `ci/nightly.ron` mapped to their checks and crates;
  - `engine/xtask/` outside the runner counted as xtask. Each subcommand whose module changed
    or uses one (`crate::<module>`) is re-run. For `main.rs`, it is each subcommand whose
    dispatch arm or handler, or a non-runner function the handler reaches, changed.
  A reader audit greps H′ for each mapped file's path and loader. A reader outside the table
  refuses.
- clause 1's overlaps: the lock (both sides member-only; rebuild from main's lock), the root
  `Cargo.toml` (both sides pass the rule above; H′ = M0 plus both sides' additions),
  `layers.ron` (a clean merge), and `ci/pre-merge.ron` (step entries only, disjoint step
  names, H′'s list = M1's with the PR's step changes applied by name);
- reach on H′'s member graph for both deltas, plus feature reach. When a delta changes any
  manifest, `cargo metadata --locked --offline --filter-platform` runs for the host and wasm32
  at both ends. A member whose resolved features or dependencies differ is reached. So is every
  member that depends on a third-party package whose features or dependencies differ. A
  `--locked` failure refuses;
- the fast check adds `check-server`, `check-test-hooks` and `check-feature-tests`. When a member
  is added or a manifest changed, it adds `cargo deny check bans licenses sources`
  (`--allow-missing deny` as in ci);
- I from the two changes' crate sets with dependents, plus a docs-to-reader map (the crates that
  `include_str!` a `*.settings.ron`, `euc_verify`'s `doc_freshness`, and the crates that read
  specs and build specs), so a `docs/` path reaches its readers;
- step 3's fast check and step 4's tests for I; a stamp naming M0, M1, I, the clause-2
  sub-clause each non-crate path used, the test counts, H′'s tree, the new members, each
  overlap and the rule that allowed it, the crates added by feature reach, and for a refusal,
  the clause that refused it.
It adds a mode; the plain `ci` and `ci --affected` are unchanged. It is the gate runner, so the
qa-lead reviews it, and its own PR merges on a full targeted gate, not a restamp.

**Done when.** Unit tests over fixture repositories, one for each of these cases:
- a refused global path;
- a lock with only member entries changed, and one with a third-party entry changed;
- a pipeline step added, and two sides adding different steps;
- an xtask helper module changed;
- a docs path reaching a settings reader;
- a new member with its path entry and layer row, run three ways: in I when it depends on a
  PR crate, outside I when it does not, and refused when it adds a third-party lock entry;
- a new external key for a crate that is already locked;
- a `[profile]` or existing-key change, refused;
- a peer edge added to `layers.ron`;
- a hunk inside `ci.rs`'s `#[cfg(test)]` module (allowed), and one in `run_pipeline` or a function
  `fn ci` calls (refused);
- a feature turned on by a new member, which reaches the crate it turns on;
- a reader of `layers.ron` added outside xtask, refused.

A replay of the last 60 merges on main reproduces the v3 table in
`reviews/stale-gate-rule-ruling.md` (8 refusals under v2, 6 under v3). A restamp of a real
recent merge pair reproduces its hand-computed I. `cargo run -p xtask -- ci` passes.

**Spec.** [build-system.md](../../modules/build-ops/build-system.md) (the pre-merge gate);
`reviews/stale-gate-rule-ruling.md`.

### BUILD-42 `xtask ci --from <step>`: a gate's tail without a copied pipeline

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | XS | — | todo |

**Goal.** Filed by `reviews/done-sweep/batch55-ruling.md`. When a full ci stops at a step (a
failure fixed in docs, a container's time limit), the rest is run by copying the pipeline's
later steps into a file by hand (`ci-logs/p4w/tail-io22.ron`); batch 55's base left six steps
after the failed one unrun, and the evidence called the failed step the last.

**Scope.** `ci --from "<step name>"` runs the pipeline from that step to its end, with the same
header and settings, stamps HEAD, tree and porcelain at start and end, and ends
`ci ok (from <step>)`. A full ci that fails prints, beside the failed step, the steps it did not
run. Unknown step names fail.

**Done when.** A test that `--from` runs exactly the named step and those after it, in order; a
failed run's log lists the unrun steps; `cargo run -p xtask -- ci`.

**Spec.** [build-system.md](../../modules/build-ops/build-system.md) (the pre-merge gate).

### BUILD-43 The threaded web variant on a pinned nightly

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | BUILD-30, PKG-24 | blocked: VER-33 rule (reviews/kern33-threads-ruling.md) |

**Goal.** `xtask web --threads` also builds the game's threaded variant into `threads/` beside the
single-threaded build. The single-threaded build is unchanged and stays on Rust 1.99. The ruling is
`reviews/kern33-threads-ruling.md` (Q1, Q3).

- **The build.** The threaded variant is built with:
  - `rustup run <NIGHTLY_TOOLCHAIN> cargo build --release --target wasm32-unknown-unknown
    -Zbuild-std=std,panic_abort`;
  - `RUSTFLAGS` with `-C target-feature=+atomics,+bulk-memory` and link arguments
    `--shared-memory --import-memory --max-memory=<package.web_threads_max_memory_mb>` plus the TLS
    exports wasm-bindgen needs;
  - its own target folder (`target/web-threads`);
  - wasm-bindgen at the version the game's lock pins (`--target web`).
- **One pin.**
  - Rename `MIRI_TOOLCHAIN` to `NIGHTLY_TOOLCHAIN`, still the one place the pin lives. It is used
    by Miri and this build.
  - Install the pin with `rust-src`.
  - CONTRIBUTING.md names the pin, its version and the install line.
  - Engine code uses no `#![feature]`: check it, for example with the layer check or a grep in
    `xtask ci`.
- **Missing toolchain.** A machine without the pin or `rust-src` skips the variant with a message.
  It fails instead when `--threads` was asked for explicitly.
- **Pre-merge step "clippy 3d client wasm32 threads".** An `Xtask` step: clippy on `euc_client`
  with `world,online,net` for wasm32 with atomics and build-std on the pin. It uses the Miri step's
  skip and fail rule:
  - failed, when the pin is missing, if the change touches `cfg(target_feature = "atomics")` code,
    `euc_kernel`'s or `euc_platform`'s web modules, `euc_rhi`'s wasm wrappers, or the pin;
  - skipped and recorded otherwise.
  `engine/ci/pre-merge.ron` is protected: a person signs the step in.
- **Settings.** Declare in `packaging-deployment.settings.ron` (section "Web", scope Project,
  phase 5, not live until read):
  - `package.web_threads_max_memory_mb`: Int 64 to 4096, default 4096, unit "MB". It is the shared
    memory's declared maximum.

**Tests.**

- Unit tests of the argument and `RUSTFLAGS` assembly, and of the pin and skip rules, in the style
  of `miri_required`.
- One evidence run in the PR: the 3D fixture built both ways, with the sizes of both `.wasm` files
  in the Built paragraph.

**Done when.**

- `xtask web --threads` writes both variants.
- The pre-merge step exists, signed by a person.
- `docs/games.md` "Browser builds" says how to build the variant.

**Spec.** [web-play.md](../../web-play.md) ("Threads", "Packaging and hosting"); AGENTS.md
toolchain lines (add the browser-threads line from the ruling when this lands).

### BUILD-44 ci needs the validation layer where the caller asks for the GPU too

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | XS | BUILD-40 | done |

**Goal.** Filed by `reviews/done-sweep/sweep-all-a1-ruling.md` row 7 (BUILD-40), as BUILD-43 there;
renumbered at marking, since `reviews/kern33-threads-ruling.md` took BUILD-43. BUILD-40 requires
the Khronos validation layer only where `xtask ci` sets `EUC_REQUIRE_GPU=1` itself; a caller that
sets it (every gate run on file: b9124849d's full ci printed "validation layer not installed" and
passed; d8f65f61f's prints "EUC_REQUIRE_GPU=1 was set by the caller") is not checked, so the
gate hosts BUILD-40 was filed for still run the Vulkan suite without the layer.

**Scope.** Require the layer whenever GPU tests are required (`EUC_REQUIRE_GPU=1`, set by the
caller or by ci) and a Vulkan driver is installed, with the same refusal and the same
`--allow-missing vk-validation`; check that xtask's manifest search and the Vulkan CTS's own
"validation layer on / not installed" agree on a host with and without the package.

**Done when.** `gpu.rs` unit tests for the caller-set case (refused, allowed with the flag);
`cargo run -p xtask -- ci` with `EUC_REQUIRE_GPU=1` set by the caller on a host with the package
prints the CTS line ending "validation layer on" and ends `ci ok`.

**Built (review, with RHI-40).** `gpu::validation` requires the layer wherever a Vulkan driver is installed and GPU tests are required: by ci, or by the caller's `EUC_REQUIRE_GPU=1`. It refuses with the same line, and `--allow-missing vk-validation` lets the run go ahead and names it. A caller's `EUC_REQUIRE_GPU=0` requires nothing. The function now also reads the layer's version for RHI-40 (`reviews/rhi40-fix-ruling.md` Scope 4), so both land as one runner change. The manifest search now follows the loader's own order (`layer_search_dirs`; the #1070 review's C1), so xtask reads the manifest the loader loads and agrees with the CTS, and the `ci:` line names the layer's library (C2). Tests: `a_driver_needs_the_validation_layer_unless_allowed` covers the caller-set cases (refused, allowed with the flag, on with the layer, nothing with `0`). One of RHI-40's three serial ci passes runs with the caller's `EUC_REQUIRE_GPU=1` and prints the CTS line ending "validation layer on"; the PR names it.

**Spec.** [build-system.md](../../modules/build-ops/build-system.md) (the pre-merge gate).

**Done.** Marked done by delegated review (Decision Maker, 2026-12-14): `reviews/done-sweep/sweep7-ruling.md` row 2: MARK; built in #1070 with RHI-40 (`d446d36a0`, the squash of PR head `5c8d44b25`), reviewed in `reviews/p4m-pr1070-review.md` (APPROVE at `571a5629`). The caller-set cases are `a_driver_needs_the_validation_layer_unless_allowed` (refused, allowed with the flag, on with the layer, nothing with `0`); a caller-set run, `ci-logs/p4m/rhi40/serialci-1-f69ce286.log`, prints "EUC_REQUIRE_GPU=1 was set by the caller" and the CTS line ending "validation layer on", and ends `ci ok (tests serial: …)`, a mode note, not a skip. Since the review's C1, xtask reads the manifest the loader loads, so it agrees with the CTS (`ci-logs/p4m/rhi40/gate-571a5629-parallel-ok.log`). Base: main `d446d36a0`'s full ci (`ci-logs/dm/main-d446d36a-full-ci.log`: every pre-merge step, resumed twice at the same commit and tree after the container's 2-hour limit, parallel on the 1.4.304 layer with 0 SIGSEGV, `ci ok`, exit 0; Miri not installed and not required).

### BUILD-45 Browser tools as step data, not runner code

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | S | — | todo |

**Goal.** Filed by `reviews/stale-gate-rule-ruling.md` (d) v3. `fn ci` decides which steps need
Chromium, the wasm32 target, clang and wasm-bindgen-cli through `plays_a_page`, so each new
browser step edits the runner (#1036, #1041) and refuses every open PR's restamp.

**Scope.** A step's `requires` takes a tool list, and `chromium` is a tool, as `deny` is:
`(name: "browser net smoke", step: Xtask(["web-net"]), requires: Some("chromium"))` or a list
form. `fn ci` reads the need from the step, and `plays_a_page` is deleted. The browser steps in
`pre-merge.ron` and `nightly.ron` declare it. The missing-tool message, `--allow-missing chromium`,
and the skipped line in the last line of output stay as they are. It is the gate runner, so the
qa-lead reviews it, and it merges on a full targeted gate.

**Done when.** A test that every `Xtask` step whose subcommand plays a page declares
`requires: chromium`; a test that a step requiring a missing chromium is failed, or skipped under
`--allow-missing chromium`; `cargo run -p xtask -- ci`.

**Spec.** [build-system.md](../../modules/build-ops/build-system.md) (the pre-merge gate).

### BUILD-46 A table of each ci file's reader crates

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4m | XS | — | todo |

**Goal.** Filed by `reviews/stale-gate-rule-ruling.md` ("Finding: main fails euc_build's pinned-pipeline
test", L138 to L141) and `reviews/p4m-pr1053-review.md` C3. `ci --affected` already tests every
crate for a change to a ci `.ron` file, since `affected_crates` returns `None` for any path
outside a member. The gap is in hand-scoped targeted gates and restamps, which pick crates by
hand: #1041's (`p4w/pr1041-gate-804ab620c.log`) and #1045's did not run euc_build's tests, and
each made main red (fixed by #1043 and #1046). The readers are not only euc_build: `euc_verify_bots`
reads `ci/nightly.ron` (`net_soak_udp.rs`), and euc_build's `profile.rs` reads `ci/profiles.ron`.

**Scope.** A reader table in euc_build, beside `PRE_MERGE`, `NIGHTLY` and `PROFILES`: each ci file
glob to the crates that read it (euc_build for `pre-merge.ron` and `profiles.ron`; euc_build and
`euc_verify_bots` for `nightly.ron`; the code-pins, det-math and web-storage files to their
checks' crates). `ci --affected` prints a changed ci file's readers, for a hand-scoped gate to
test; BUILD-41's restamp and its reader audit use the same table, so BUILD-41 depends on this WP.
`affected_crates` keeps returning `None` for ci paths: `--affected` is not narrowed, and
`affected.rs` (runner code under v3) is not changed.

**Done when.** Tests: a change to `ci/pre-merge.ron` alone still selects every crate under
`--affected`; the table names euc_build for `pre-merge.ron`, and euc_build and `euc_verify_bots`
for `nightly.ron`; a grep test fails on a workspace reader of a `ci/` path, or of its constant,
that the table does not list. `cargo run -p xtask -- ci`.

**Spec.** [build-system.md](../../modules/build-ops/build-system.md) (the pre-merge gate).

### BUILD-47 An x86-64-v3 `server-ship` build for dedicated servers

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | — | todo |

**Goal.** Filed by ENV-30's ruling (Decision Maker, 2026-12-17). Look at a `server-ship` target
built for x86-64-v3 (AVX2) for dedicated servers, where buoyancy and other batched queries
weigh most, so vectorised kernels get twice the lanes with no code change. Clients stay on the
baseline target. Rust contracts no `a * b + c` into a fused multiply-add, so a v3 build must give
the same bits as a v1 build; this WP proves it rather than assumes it.

**Done when.** A decision written here on whether to ship it (with what it costs in build time
and server hosts that lack AVX2); if yes, the profile, `the_same_water_gives_the_same_bits` and the
determinism double run passing across a v1 and a v3 build, and `cargo run -p xtask -- ci`.

**Spec.** [build-system.md](../../modules/build-ops/build-system.md) (profiles); ENV-30.

### BUILD-48 The cargo-vet store and the vet step

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | — | review |

**Goal.** Filed by `reviews/build13-ruling.md` §2, split from BUILD-13. cargo-vet was never set
up: there is no `supply-chain/`, no vet step, and only `euc_build`'s `tool_missing` and
`install_hint` tests know the name. The policy is set by `reviews/build48-ruling.md` (Decision
Maker, delegated, 2026-12-21) and its Addendum, the owner's answer on new crates.

**Read first.** `reviews/build48-ruling.md`, all of it: it has the exact ron entries, the check's
rules, the sign-offs and what the implementer must not do. It amends `reviews/build13-ruling.md` §2.

**Policy.** A line is a crate's major and minor version; for `0.0.z` every version is its own line.

| Change | Who may admit it | Record |
|---|---|---|
| Patch bump within a recorded line, same criteria | An agent, in the PR that makes the bump; the version is at least 7 days old unless it fixes a published advisory | Exemption, `notes = "patch: <reason>"` |
| New major or minor line of a recorded crate, or stronger criteria | A person, or a delegated ruling | Exemption, `notes = "line: reviews/<file>.md"` |
| New crate, direct or transitive | A delegated ruling, or a person (BUILD-D6) | Exemption, `notes = "new: reviews/<file>.md"`, or that person's audit in `audits.toml` |

An exemption records that nobody audited the version. Only the person who did an audit records it,
under their own name; an agent or a delegated ruling never does. Any version change to `ml-kem`,
`module-lattice` or `keccak` still needs a person's review (`reviews/tran48-ruling.md`). Criteria are
cargo-vet's own defaults: `safe-to-deploy`, and `safe-to-run` for crates reached only through
dev-dependencies.

**Scope.**

- `engine/supply-chain/`, written by `cargo vet init` (0.10.5): every registry crate in the lock is
  an exemption, with no imports, trusted entries, custom criteria or `[policy]` tables. Beside it,
  `baseline.txt` lists those exemptions; it never changes after the merge, and xtask pins its hash.
- `xtask check-supply-chain`, which needs no cargo-vet and refuses any record outside the policy
  (the ruling's (d) lists the rules).
- Two steps after cargo deny in `engine/ci/pre-merge.ron`: "supply chain check", and "cargo vet"
  (`vet --locked --frozen`, offline). A missing or older cargo-vet fails unless
  `--allow-missing vet`; the floor and the install hint are 0.10.5.
- cargo-vet 0.10.5 in `.claude/hooks/session-start.sh` and `.github/workflows/engine.yml`.
- `engine/supply-chain` in `agents/protected-areas.ron` (owners `security`, `architect`).
- AGENTS.md and CONTRIBUTING.md: the policy table, and that agents never run `cargo vet certify`,
  `trust`, `import`, `regenerate`, `renew` or `record-violation`. The module spec and `progress.md`
  lines the ruling's (e) names.

**Tests.** `the_engine_store_passes_its_check`, `the_baseline_is_pinned`,
`a_patch_bump_needs_a_recorded_line`, `a_new_line_needs_a_review_naming_it`,
`a_new_crate_is_refused_without_a_ruling_or_an_audit`, `a_new_crate_needs_a_review_naming_it`, `a_crypto_crate_is_never_a_patch_bump`,
`stronger_criteria_need_a_review`, `imports_trust_and_policy_are_refused`,
`an_audit_needs_who_and_notes`, `a_locked_package_with_no_record_is_refused`.

**Done when.** `cargo test -p euc_build -p xtask`; `cargo vet --locked --frozen` passes with no
network; `check-supply-chain` and `check-plan` pass; `cargo run -p xtask -- ci` ends `ci ok`, with
any `--allow-missing` named in the PR.

**Answered by a person** (2026-12-22). A crate new to the engine needs the Decision Maker's approval,
without an audit. The ruling's Addendum gives the `new:` form that `check-supply-chain` accepts.

**Spec.** [build-system.md](../../modules/build-ops/build-system.md) (Data formats, `vet` audits;
BUILD-D6); `reviews/build48-ruling.md`; `reviews/build13-ruling.md` §2.

### BUILD-49 Signature checks on vet imports

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P7 | S | BUILD-48 | blocked: decision (which audit sets to import; upstream publishes no signed audit format) |

**Goal.** Filed by `reviews/build13-ruling.md` §2, split from BUILD-13: the module spec's v3 row,
"supply-chain signature checks on vet imports".

**Scope** (outline). Imports pinned in `imports.lock`, with each import's source and digest
checked against an allow list a person keeps.

**Spec.** [Evolution path](../../modules/build-ops/build-system.md#evolution-path) v3;
`reviews/build13-ruling.md` §2.

### BUILD-50 Console rows in the release matrix

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P6 | XS | BUILD-13, PKG-10 | blocked: decision (console SDK access) |

**Goal.** Filed by `reviews/build13-ruling.md` §3, split from BUILD-13, which ships no console
rows: `ReleaseKind` has no console kind, and a `kind: Console` row fails to parse.

**Scope** (outline). A `Console` kind, and triples from the vendor SDK, kept out of the repository
if its licence requires it.

**Spec.** [Evolution path](../../modules/build-ops/build-system.md#evolution-path) v3;
`reviews/build13-ruling.md` §3.

### BUILD-51 Several test programs at once, and a smaller check per merge

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | S | BUILD-08, RHI-40 | review |

**Goal.** Ollie asked for a faster full check. `cargo test` runs its test programs one after
another, and on a validation layer older than 1.4.304 each program also runs its tests one at a
time (RHI-40), so the main test step took about 3 h 20 min on four cores that were 30% busy. The
layer's race is inside one process, so separate programs can run together on either layer.

On 2026-12-23 Ollie chose a full check once a day on `main` and a smaller one before each merge.
`--affected` could not be that smaller check: any changed doc tested everything, and it followed
dev-dependencies onwards, so nearly every engine crate reached 109 of 121.

**Scope.** `xtask ci --test-jobs <N>`, off unless given; the crates `--affected` selects; the rule in
AGENTS.md and CONTRIBUTING. `engine/ci/pre-merge.ron` is unchanged.

**Built (review).** `xtask/src/test_jobs.rs`. `cargo test --no-run` builds what the step always
built. `cargo test --tests` then runs with `xtask test-record` as cargo's runner, which writes down
each program's arguments, folder and the variables cargo set instead of starting it. The step fails
unless those are exactly the test programs cargo built. They run N at a time, longest first by the
last run's times (`target/ci/test-times.json`), each with its output printed in one piece, and then
`cargo test --doc` runs as usual. `RUST_TEST_THREADS` and `EUC_REQUIRE_GPU` reach every program as
before. Unlike `cargo test`, the step runs every program and names each that failed. The report has
`test_jobs`, the last line says `test programs at once: N`, and N is part of a run's options, so
`--resume` with another N is refused.

`affected.rs` selects the crate a changed path is in, and the crates whose sources name the path or
a folder it is in. A file built in by `include_str!`, `include_bytes!` or a build script counts as a
change to the crate; one only read at run time reaches that crate's own tests. A crate whose tests
climb above it and list folders counts as reading everything under `engine/` but the Markdown, and
`READS` lists the few files a crate reads that its sources do not name. `xtask`'s own tests always
run. A changed
`[workspace.dependencies]` entry or locked package reaches the crates that take it. From the changed
crates it follows normal and build dependencies all the way, then dev-dependencies one step. The
toolchain, `engine/.cargo` and the rest of the workspace manifest still reach everything, and so do
the files that decide what is checked.
`xtask affected` prints the list, and the last line of an affected run names its size.

**Measured (2026-12-23, four cores, software Vulkan).** 30 of the test programs took 403 s one at a
time, 199 s two at a time and 120 s four at a time, with the same 745 tests passing. All 999 took
72 min at four at once with other builds running; one at a time they take 3 h 18 min to 3 h 55 min.
Replayed on PRs 1119 to 1138, the smaller check runs 65% of the main test step's time on average:
4% to 23% for seven of them, 49% for one, 86% to 99% for five that change a crate most others are
built on, and all of it for the seven that change what the check runs or `engine/ci/`. The choices
were compared with the files the test programs open (13,306 files outside their own crate, in 38
crates): every one is covered. The first 29 programs, which had ended before the watch began, were
not in it, except `doc_freshness`.

**Ruling.** `reviews/build51-ruling.md` (Decision Maker, delegated, 2026-12-23): `--test-jobs 4` may
be used for merges and the daily run, on its conditions.

**Tests.** `test_jobs::tests`; the last line in `euc_build`'s `ci.rs` tests; the options text in
`resume.rs`'s; `affected::tests`; `affected_follows_what_is_built_on_a_crate_then_the_tests_that_use_it`.

**Spec.** [build-system.md](../../modules/build-ops/build-system.md) (CI graph).

### BUILD-52 Physics tests that run faster in debug

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | S | BUILD-51 | review |

**Goal.** The pursuit tests take about 80 CPU minutes a physics step in debug and about 90 s in
release. Bring the debug time down without fewer runs. Filed by `reviews/veh34-ruling.md`.

**Scope.** Optimise `euc_physics`, `euc_vehicles` and what they spend their time in (`euc_math`,
Rapier) in the profile the tests use, at level 1 or 2. Debug assertions and overflow checks stay on,
and a test shows that they do. Measure the build time from clean and after a change to
`euc_physics`, and the merge check, before and after. If the merge check does not get faster as a
whole, bring it back.

**Tests.** Every golden and the determinism double run are unchanged.

**Built (review).** `[profile.dev.package]` in `engine/Cargo.toml` compiles `euc_physics`,
`euc_vehicles`, `rapier3d` and `parry3d` at level 2 in every debug build. The test programs
themselves and all other crates stay at level 0. CPU time on a cloud container of 4 cores,
2026-12-29, without incremental builds, one pursuit test (`keeps_alongside_without_a_touch`):

| Optimised | The test | Built again after a change to `euc_physics`, with one test program |
|---|---|---|
| nothing, as before | 35.5 s | 24 s |
| physics and vehicles at 1 | 8.2 s | not measured |
| the same, and `euc_math`, Rapier, parry and their maths crates at 2 | 6.1 s | 118 s |
| physics and vehicles at 2 | 3.8 s | 158 s |
| **the four crates at 2** | 2.8 s | about 160 s |
| the same, and `euc_math` | 2.7 s | 164 s |
| those, and Rapier's maths crates (nalgebra, simba, glam, wide) | 2.7 s | 160 s |
| those, and `euc_ecs`, `euc_world`, `euc_kernel` | 1.5 s | not measured |

The last row is left out: nearly every crate is built on those three, so each change to one would
cost everybody. `euc_math` is left out because it gains almost nothing, reaches nearly every crate,
and one of its tests compares the sign of a NaN with an old formula's, which differs as soon as the
crate is optimised, in release builds too. A machine under other load gave these; CPU time is less
touched by it than the clock.

- The 182 runs of the test programs of `euc_physics` and `euc_vehicles`, both steps, take 52 CPU
  minutes together, 13 minutes of clock with 4 at once. Before, `pursuit_box` alone took about 80 CPU
  minutes a step; now it takes about 6.
- From clean the four crates cost about 4 CPU minutes for the first build. The merge check builds
  `euc_physics` with four sets of features, so it costs it some 10 to 20 CPU minutes and saves
  hours. In the merge check that it went in with, the part with physics and vehicles took
  18 minutes for 68 before, and the Rapier step 22 for 73 (`reviews/build52-ruling.md`).
- Debug assertions and overflow checks stay on: `a_debug_build_keeps_its_checks` in both crates
  overflows a number, and `what_debug_builds_optimise_keeps_its_checks` in `xtask` refuses any key
  but `opt-level` there, and `"*"`.

**Spec.** [build-system.md](../../modules/build-ops/build-system.md) (CI graph).

### BUILD-53 Physics tests unoptimised, at night

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | S | BUILD-52 | todo |

**Goal.** Since BUILD-52 no check runs the physics crates as a game's debug build does, at level 0.
Filed by `reviews/build52-ruling.md`.

**Scope.** A step in `engine/ci/nightly.ron` runs the tests of `euc_physics` and
`euc_vehicles` with the four crates of BUILD-52 at level 0, and those of `euc_nav` and `euc_population` with these two
at level 0 as well (BUILD-54), on the in-house step. Its limit is one
and a half times the measured time. If it takes over 2 hours, `pursuit_box` and `pursuit_limits` are
left out by name. The nightly pipeline runs only when somebody starts it, so say here when it last
did.

**Tests.** The step fails if one of those crates is optimised after all.

**Spec.** [build-system.md](../../modules/build-ops/build-system.md) (CI graph).

### BUILD-54 Traffic tests that run faster in debug

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | S | BUILD-52 | review |

**Goal.** The traffic tests became the slowest of the merge check: in the check of 2026-12-29 `trips` took about 27
minutes and `traffic` about 20, on several cores each. Bring that down without fewer runs.

**Scope.** As BUILD-52, for `euc_population` and `euc_nav`.

**Tests.** `a_debug_build_keeps_its_checks` in both crates; `what_debug_builds_optimise_keeps_its_checks` in `xtask` as it
is. Every golden and hash is unchanged.

**Built (review).** Both at level 2, with their test programs, as the setting is a crate's. Clock on a cloud
container of 4 cores, 2026-12-29, without incremental builds:

| Optimised | `a_town_of_trips_gets_there` | All of `euc_population`'s test programs built again after a change to `euc_nav` |
|---|---|---|
| neither, as before | 366 s (633 s of CPU) | 13 s (31 s of CPU) |
| `euc_population` | 85 s | not measured |
| **both** | 68 s (120 s of CPU) | 60 s (215 s of CPU) |

Alone on the machine all of `trips` takes 2 min 4 s, `traffic` 48 s and `congestion` 2 min 30 s. In the
merge check, four programs at once, `trips` takes 5.8 min against 27.3 before and `traffic` 2.4 against 19.1; the
slowest of the crate is `congestion`, 8.3 min. Tests that look at less in an unoptimised
build still do.

**Spec.** [build-system.md](../../modules/build-ops/build-system.md) (CI graph).

### BUILD-55 `affected` counts only the crates that build a changed package

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | S | - | todo |

**Goal.** A change to one third-party package in `Cargo.lock` tests every member whose locked packages include it, even
where the feature that brings it in is off. For `zbus` that is 108 crates, and by `cargo tree` only seven build it, and
`euc_platform` with its `accessibility` feature. Filed by `reviews/rustsec-2026-0752-ruling.md`.

**Scope.** For a lock change, `xtask affected` reads the features as the steps of the check resolve them, and adds the
crates whose tests read the lock. When in doubt a crate counts as affected.

**Tests.** A package behind a feature that no step turns on for a member leaves that member out; one that a step turns
on keeps it in; the crates that read the lock are always in.

**Spec.** [build-system.md](../../modules/build-ops/build-system.md) (CI graph).

## Module rules for implementers

1. Shipping profiles never enable `editor` or `tools`, and `server-ship` never links a `client` crate.
2. No normal dependency from a lower layer to a higher one; the only upward edge allowed is a
   dev-dependency on `euc_verify_harness`.
3. `euc_build` does not depend on `euc_verify`, `euc_knowledge` or `euc_agents`; it execs them.
4. `#![forbid(unsafe_code)]` in `euc_build` and `xtask`.
5. A new third-party dependency is a proposal until a delegated ruling or a person approves it
   (`reviews/build48-ruling.md`, Addendum). A licence outside `deny.toml` still needs a person.
