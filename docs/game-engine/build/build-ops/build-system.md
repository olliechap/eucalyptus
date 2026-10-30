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
  (BUILD-08, review); `profile.rs` loads `engine/ci/profiles.ron`, checks the shipping rules and
  turns a profile into a Cargo invocation (BUILD-07, review). It runs nothing itself: `xtask ci`
  and `xtask build` exec Cargo.
- `xtask` (945 lines): `check-deps` against the layer map in `engine/layers.ron`, read through
  `euc_agents::LayerMap` as agent orchestration's plan validator reads it (normal
  `[dependencies]` only; BUILD-05, review; the file is a protected area for the architect), `check-settings`, `check-plan` and `plan` (this folder's checker), `ci`
  (the steps of `engine/ci/pre-merge.ron`, `--affected`, a report in `target/ci/report.json`),
  `package`, `repro`, `budgets-sync`, `build --profile` (BUILD-07, review; a shipping server
  build refuses a client or tool crate in its closure; `--time` writes clean and incremental times
  to `target/build-times/` for the baseline a person commits), `hot-build`, `check-hot-reload`,
  `codegen` and `schema` (BUILD-09, review: `euc_build::hot` and `euc_build::codegen` hold the
  logic; the codegen tools themselves are not built yet, so `codegen` names each missing one).
- `.github/workflows/engine.yml` runs the same steps, but the repository's Actions minutes are used
  up, so `cargo run -p xtask -- ci` on a person's or agent's machine is the gate for now.
- The workspace is on edition 2024 (BUILD-06, review). `rustfmt.toml` keeps the 2021 format
  style; the `collapsible_if` sites are let chains now and clippy denies every warning in the
  pre-merge pipeline, `gate.clippy` and the workflow alike. Environment writes go through `euc_platform::env::set_startup_var`.
- Nothing checks that sim and server crates stay free of window, GPU and audio code (README §7.1
  rule 5). `euc_platform` pulls `winit` and `gilrs` into every crate above it (PLAT-01 fixes the
  crate; BUILD-02 adds the check).
- Clock reads and hash containers in sim crates (counted on `7ae8947`): `euc_ecs` 5 clock reads
  and 9 hash-container uses, `euc_nav` 1 and 10, `euc_nav_build` 0 and 2, `euc_script` 3 and 0,
  `euc_reflect` 0 and 5, `euc_gameplay` 0 and 1. The kernel, platform, diagnostics, transport and
  audio read the clock by design.
- **Missing:** the editor, console and cook-worker profiles, the committed build-time baseline,
  the codegen tools (schema, cvars, bindgen) and `check-hot-reload` in the pre-merge pipeline, the forge hook, warm snapshots, remote execution. Settings: 5 keys,
  4 live (`build.jobs`, `build.sccache`, `build.affected_tests`, `build.pre_merge_timeout_min`).

## Work packages

### BUILD-01 Crate sides in Cargo metadata

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| M0 | S | — | review |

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

### BUILD-02 `xtask check-server`

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| M0 | M | BUILD-01, PLAT-01 | review |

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

### BUILD-03 Refresh the docs that describe removed games as present

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| M1 | M | — | review |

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

### BUILD-04 Determinism lints

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| M0 | M | BUILD-01, NAV-01 | review |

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

**Done when.** `cargo clippy --workspace --all-targets -- -D warnings`; `cargo test`;
`cargo run -p xtask -- ci`.

**Review.** Every `#[allow]` has a reason; no behaviour change in sim crates beyond iteration order
(state hashes from ECS-01 unchanged or explained).

### BUILD-05 Layer map as data

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| M1 | S | BUILD-01 | review |

**Goal.** `LAYERS` and `PEERS` move from `layers.rs` to `engine/layers.ron`, read by `xtask`,
`euc_knowledge` and agent orchestration's plan validator, so the map has one source.

**Tests.** `xtask` layer tests read the RON; a round-trip test proves the RON equals the old table.

**Done when.** `cargo test -p xtask -p euc_knowledge`; `cargo run -p xtask -- check-deps`;
`cargo run -p xtask -- ci`.

**Review.** `engine/layers.ron` is added to `agents/protected-areas.ron` in the same PR, marked for a
person's approval.

### BUILD-06 Edition 2024

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| M1 | L | BUILD-04 | review |

**Goal.** The workspace builds on edition 2024 with no behaviour change.

**Steps.** `cargo fix --edition` crate by crate in layer order, one commit per group; fix
`unsafe extern`, `gen` keyword, RPIT capture and `if let` scope changes by hand; set
`edition = "2024"` in `[workspace.package]`.

**Done when.** `cargo test`; `cargo run -p xtask -- ci`.

**Review.** No public API change; tail-expression drop order changes reviewed in `unsafe` and lock
code.

### BUILD-07 Build profiles and a build-time baseline

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| M1 | M | BUILD-01 | review |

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
- Person check: the build-time baseline on the reference machine. Run
  `cargo run -p xtask -- build --profile client-ship --time` and the same with `server-ship`. The
  clean and incremental wall times from `target/build-times/<profile>.json` go into
  `verify/baselines/` in a commit of their own, which a person approves (`qa-lead` owns that
  protected area). No build-time baseline is committed yet.

### BUILD-08 CI graph as data and `CiReport`

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| M1 | M | — | review |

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

### BUILD-09 Hot builds and codegen hooks

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3a | M | BUILD-08, SCRIPT-01 | review |

**Scope.** The hot-build driver for scripting's plugin crates, `check-hot-reload` lints, codegen
stubs that exec missing tools with a clear error.

**Spec.** Task slicing step 6.

### BUILD-10 Shared cache and warm snapshots

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | L | BUILD-07 | todo |

**Scope.** A shared sccache or cache folder for agents and cook workers; warm snapshots so a new
worktree starts with a built target.

**Spec.** Task slicing step 8; [Evolution path](../../modules/build-ops/build-system.md#evolution-path) v2.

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
| P5 | M | BUILD-08 | todo |

**Scope.** PC and future console targets as pipeline data; supply-chain checks on `cargo vet`
imports.

**Spec.** [Evolution path](../../modules/build-ops/build-system.md#evolution-path) v3.

### BUILD-14 v3 hermetic builds

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P7 | XL | BUILD-11 | todo |

**Scope.** Hermetic REAPI for link and cook-worker actions.

**Spec.** [Evolution path](../../modules/build-ops/build-system.md#evolution-path) v3.

### BUILD-15 Games in their own repositories

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3c | XS | — | review |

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

### BUILD-16 Ship feature-graph check

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| M1 | S | BUILD-07, MEM-05 | todo |

**Scope.** `xtask build` for a profile that ships checks the resolved feature graph (`cargo tree -e
features` or `cargo metadata`), not only the profile's own feature list, and refuses it when
`euc_memory/leak-sampling` or any feature in `DEV_ONLY_FEATURES` appears, naming the crate that
turned it on. Today a game crate passed with `-p` that depends on `euc_diagnostics` with `tools`, or
on `euc_memory` with `leak-sampling`, would compile the leak sampler into a shipping build. Also
build `euc_memory` without `leak-sampling` in `xtask ci`, since `cargo test -p euc_memory` turns the
feature on through its dev-dependency on itself and never compiles the stub.

**Spec.** Module spec Profiles that matter; `euc_build::profile`;
`reviews/mem01-04-protected-review.md`, #111 (follow-up F5).

### BUILD-17 Commit the engine's Cargo.lock

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P3c | XS | MCP-17 | todo |

**Goal.** The engine commits `engine/Cargo.lock`, CI checks that the committed lock is the one the
build uses, and a game made by `games_create` starts from the crates.io versions the engine
tested. Today `engine/.gitignore` ignores the lock, so every checkout, CI run and new game
resolves its own versions.

**Read first.** `engine/.gitignore`, `engine/ci/pre-merge.ron` and the `CiStep` kinds in
`euc_build`, `CONTRIBUTING.md`, `docs/games.md`, MCP-17's Built paragraph and the engine-mcp spec's
`games_create` text, and the agent-orchestration spec's rule that `Cargo.lock` is never in a task's
write set (this WP is the dedicated dependency task that rule names; Ollie approved it on
2026-10-30).

**Change.** `engine/.gitignore` stops ignoring `Cargo.lock`, and `engine/Cargo.lock` is committed.
One new pre-merge step, `lockfile`, runs early. `CONTRIBUTING.md`, `docs/games.md`, the README
Building section that `games_create` writes, the engine-mcp spec and MCP-17's Built paragraph
stop saying the engine has no lock.

**API.** None.

**Steps.**
1. Generate the lock from current `main` with the pinned toolchain (`cargo metadata` or a build),
   not with `cargo update`, so no version moves beyond what CI already resolves; commit it.
2. The `lockfile` step fails when the lock is stale or not committed: `cargo metadata --locked`
   (Cargo refuses to rewrite a stale lock) and a check that `git status --porcelain
   engine/Cargo.lock` is empty, since `cargo run -p xtask` may already have rewritten it before
   `ci` starts. Its message says to commit the rewritten lock in the same change as the manifest
   edit that caused it.
3. `CONTRIBUTING.md`: a change that adds, removes or bumps a dependency commits the lock change
   with it, uses `cargo update -p <crate>` for one crate and never a bare `cargo update` outside a
   dependency-refresh change, and passes cargo-deny.
4. Docs: `docs/games.md` and the README text `games_create` writes say the new game starts from
   the engine's lock at its rev, and that moving the rev means taking the engine's lock at the new
   rev. MCP-17's code already copies the lock when the commit has one; no code change there.

**Tests.** The `lockfile` step fails on a scratch copy with a stale lock and with an uncommitted
lock, and passes on a clean checkout (a test of the step in `euc_build` or xtask, using a temporary
git repository; no network). `games_create` from a commit with the lock already has a test
(MCP-17).

**Settings.** None.

**Done when.** `cargo run -p xtask -- ci` on a clean checkout leaves `git status` clean;
`git ls-files engine/Cargo.lock` lists the lock; a game made by `games_create` at the merge commit
keeps every registry version of the engine's lock on its first `cargo metadata`.

**Review.** The lock is generated, not hand-edited, and moves no version beyond what `main`
already resolves; the new step is cheap (metadata only, no build) and adds no network access;
the pre-merge change needs the CI pipeline's (qa-lead) sign-off, which a delegated reviewer may
give.

## Module rules for implementers

1. Shipping profiles never enable `editor` or `tools`, and `server-ship` never links a `client` crate.
2. No normal dependency from a lower layer to a higher one; the only upward edge allowed is a
   dev-dependency on `euc_verify_harness`.
3. `euc_build` does not depend on `euc_verify`, `euc_knowledge` or `euc_agents`; it execs them.
4. `#![forbid(unsafe_code)]` in `euc_build` and `xtask`.
5. A new third-party dependency is a proposal until a person records the licence check (and a
   `cargo vet` audit once vet is set up).
