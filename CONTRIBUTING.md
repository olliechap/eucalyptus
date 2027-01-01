# Contributing to Eucalyptus

Thanks for helping. Eucalyptus is built by people and AI agents together, and both follow the same
rules. This page is the short version; the full rules are in the build plan.

## Before you start

1. Read [`AGENTS.md`](AGENTS.md). It is short and applies to people too.
2. Find the work. Most changes are a work package (WP) in a module's build spec under
   [`docs/game-engine/build/`](docs/game-engine/build/README.md). `cargo run -p xtask -- plan --ready`
   lists the WPs whose dependencies are done. For anything else, open an issue first so the change
   can be matched to a module spec.
3. Read the module spec in [`docs/game-engine/modules/`](docs/game-engine/README.md#10-module-index)
   and the WP in full. The spec is the source of truth for design; a change that needs a different
   design changes the spec first, in a reviewed pull request.

## Setting up

Install [rustup](https://rustup.rs/); `rust-toolchain.toml` pins Rust 1.99 with rustfmt, clippy and `llvm-tools` (the packer strips shipping binaries with its `llvm-objcopy`).
On Debian or Ubuntu, the engine also needs:

```bash
sudo apt-get install pkg-config cmake libudev-dev libasound2-dev libxkbcommon-dev libwayland-dev \
  libxkbcommon-x11-0 mesa-vulkan-drivers vulkan-validationlayers
```

`libudev-dev` lets SDL3, the gamepad backend, find and hot-plug pads (SDL builds without it when
the header is missing, and then misses them) and `libasound2-dev` builds the audio backend; `cmake` (3.16 or later) builds libopus, the audio codec, and SDL3, the gamepad
backend; the clipboard (arboard, X11 through x11rb) needs no system package of its own; `mesa-vulkan-drivers` gives GPU tests a software Vulkan device (lavapipe) on
machines without a GPU, which the Vulkan loader finds like any other driver. On a host where it
does not, point the loader at it in the shell before running anything
(`export VK_DRIVER_FILES=/usr/share/vulkan/icd.d/lvp_icd.json`): no engine code writes the process
environment. `vulkan-validationlayers` is the Khronos validation layer: where a Vulkan driver is
installed, `xtask ci` makes the GPU tests run and fails before its first step unless the loader
lists `VK_LAYER_KHRONOS_validation`, since the layer is the only automatic check of the Vulkan
backend's calls (`--allow-missing vk-validation` runs without it, and the last line says so).
This holds when you set `EUC_REQUIRE_GPU=1` yourself too (BUILD-44); `EUC_REQUIRE_GPU=0` requires
nothing.

The layer should be 1.4.304 or later. Older layers, such as Ubuntu 24.04's 1.3.275, keep every
instance's and device's data in one map with no lock, so a test that creates or drops a device
crashes other tests' Vulkan calls in the same process now and then
([Vulkan-ValidationLayers#4391](https://github.com/KhronosGroup/Vulkan-ValidationLayers/issues/4391);
RHI-40). On such a layer `xtask ci` still runs every test with the layer on, but one at a time
(`RUST_TEST_THREADS=1`), which makes the test step slower, and its `ci:` line and last line say
so. Installing a newer layer is for people. Agents use the packaged layer and never download, unpack
or build one (`reviews/validation-layer-ruling.md`). To run tests in parallel, install a newer
layer: the LunarG Vulkan SDK's Linux tarball at 1.4.304.0 or later, or a build of
[Vulkan-ValidationLayers](https://github.com/KhronosGroup/Vulkan-ValidationLayers) at tag
`vulkan-sdk-1.4.304.0` or later. Put its manifest (`VkLayer_khronos_validation.json`) in
`/etc/vulkan/explicit_layer.d`, with `library_path` set to the absolute path of its
`libVkLayer_khronos_validation.so`. The loader reads `/etc` before `/usr/share`, where Ubuntu's
package keeps its own manifest, and uses the first manifest that names the layer. The path must
be absolute: a bare file name is resolved by the system's library search, which can open the
package's older `.so` while the manifest says 1.4.304 (RHI-40 findings, phase 2). Naming the
folder in `VK_ADD_LAYER_PATH` works too, with the same absolute `library_path`. xtask searches
the loader's folders in the loader's order (`VK_ADD_LAYER_PATH`; then `VK_LAYER_PATH` in place
of `~/.config`, `/etc/xdg`, `/etc`, `~/.local/share`, `/usr/local/share` and `/usr/share`, or
their `XDG_*` variables), reads the version from the first manifest's `api_version`, and names
that manifest and its library on the `ci:` line.
Windows needs the usual Rust linker (Visual Studio's C++ build tools) and
CMake on `PATH` (the "C++ CMake tools for Windows" component or cmake.org's installer). macOS needs
the Xcode command line tools and CMake (`brew install cmake`).

`xtask ci` also needs cargo-deny 0.20 or later, the version `engine/deny.toml` is written for, and
cargo-vet 0.10.5, the version that writes `engine/supply-chain/` (a later one may refuse the store):

```bash
cargo install cargo-deny --locked --version 0.20.2
cargo install cargo-vet --locked --version 0.10.5
```

Claude Code cloud sessions get both from `.claude/hooks/session-start.sh`, which downloads the
prebuilt binaries when the session starts; it does nothing on a local machine.

`cargo run -p xtask -- instr`, the instruction-count report for hot-path benches (VER-16), needs
valgrind 3.20 or later (`sudo apt-get install valgrind`) and so Linux; `xtask ci` does not run it.
Without valgrind it prints `n/a` for each bench.

Building a game for the browser (`cargo run -p xtask -- web`, BUILD-30) needs the wasm32 target,
which `rust-toolchain.toml` installs, and `wasm-bindgen-cli` at exactly the `wasm-bindgen` version
`Cargo.lock` pins (xtask checks it and prints the line to run when it differs):

```bash
cargo install wasm-bindgen-cli --version 0.2.130 --locked
```

It also needs `clang` on `PATH`, which compiles libzstd (`zstd-sys`) and, for a client with
`net`, `ring`'s packet AEAD (TRAN-34) for wasm32: `apt-get install
clang` on Debian or Ubuntu, LLVM's installer on Windows (`winget install LLVM.LLVM`, then add
`C:\Program Files\LLVM\bin` to `PATH` and open a new terminal), and on macOS Homebrew's LLVM
(`brew install llvm`, then put `$(brew --prefix llvm)/bin` first on `PATH`), since Apple's clang
has no wasm32 target. `xtask web` checks this before it builds and prints the line for your OS. A
clang under another name works through `CC_wasm32_unknown_unknown` (or `TARGET_CC`).

`xtask ci`'s browser smoke (VER-31) builds the engine's 2D fixture that way and plays it in a
headless Chromium, then plays its web release (`--package`, VER-70), so the gate needs all of the above and a Chromium. xtask takes the one named
by `CHROME`, then Chrome or Chromium on `PATH`, then desktop Chrome in its usual install folder on
Windows or macOS, then Playwright's (`npx playwright install --with-deps chromium`). It needs no
GPU (SwiftShader). For the check on real hardware (VER-40), use desktop Chrome: Playwright's
Chromium may give no WebGPU adapter there. Its first line names the browser it started. Without them the step fails; `--allow-missing chromium` skips it, and
the last line says so. Where there is no browser, `cargo run -p xtask -- web --smoke --no-browser`
(add `--package` for the web release) needs everything above but the Chromium: it builds the page
and checks, without playing it, that the JS provides every import of the wasm and that every wasm
export the JS calls exists (VER-55). It is not the gate's step, which still plays the page. `--page <file>`
checks a game's own page against the build the same way (VER-57). `xtask web` builds a game from
outside the engine under `engine/target/web-games/`, so the game's folder need not allow running
programs; `--target-dir` or `CARGO_TARGET_DIR` overrides it (VER-58).

`xtask ci`'s wasm tests (`cargo run -p xtask -- wasm-test`, BUILD-33) run the tests that exist
only in a browser build on wasm32 in node, with the `wasm-bindgen-test-runner` that the same
`cargo install wasm-bindgen-cli` line installs, so they need node on `PATH` too. Without them the
step fails; `--allow-missing wasm-test` skips it, and the last line says so.

`xtask web --package` runs binaryen's `wasm-opt -Oz` when it finds binaryen 110 or newer (PKG-27):
an older one, such as some distributions' packages, writes a wasm that does not start, so it is
not run and the report says so. Upstream releases are at
<https://github.com/WebAssembly/binaryen/releases>; put `wasm-opt` on `PATH` or name it in
`EUC_WASM_OPT`.

Build output goes to `engine/target/`. If the repository sits in a synced folder (OneDrive,
Dropbox), point `CARGO_TARGET_DIR` outside it. Give each checkout or worktree its own target directory: cargo
can link one checkout's crates into another's build when they share one (NETC-27). `CARGO_PROFILE_DEV_DEBUG=0` and
`CARGO_INCREMENTAL=0` keep the target folder small.

### Warm builds: snapshots and sccache

Both are optional and local to one machine; `xtask ci` needs neither and gives the same results
with or without them. They keep their files in one cache folder: `EUC_CACHE_DIR`, else
`~/.cache/eucalyptus` (`$XDG_CACHE_HOME/eucalyptus`, or `%LOCALAPPDATA%\eucalyptus` on Windows).

```bash
cargo run -q -p xtask -- cache snapshot            # save engine/target under the current key
cargo run -q -p xtask -- cache restore --replace   # put the snapshot for the key in engine/target
cargo run -q -p xtask -- cache status              # key, snapshots, sccache
cargo run -q -p xtask -- cache prune               # apply the retention limits now
eval "$(cargo run -q -p xtask -- cache env)"       # turn sccache on in this shell
```

A snapshot is keyed by `Cargo.lock`, the toolchain, Cargo's config files and the environment that
changes outputs (`CARGO_PROFILE_*`, `CARGO_INCREMENTAL`, `RUSTFLAGS` and the like), so export the
same variables when you snapshot and when you restore. A key that differs is a miss, never a stale
build: restore then prints `cache miss` and the lines that differ, and exits 0 (`--require` makes
it exit 3). Third-party crates always come back. Workspace crates come back only into the same
folder with the same source tree; anywhere else Cargo builds them again. `--replace` is needed
because `cargo run` builds xtask into the target folder first, which takes about half a minute; to
skip that in a new worktree, run an xtask another checkout already built and name the workspace:
`../main/engine/target/debug/xtask cache restore --workspace engine` (on Windows, where a running
program's folder cannot be moved, this is the way). Snapshots are pruned to
`build.snapshot_keep` and `build.snapshot_max_gib`, least recently used first.

sccache is a separate program (`cargo install sccache --locked`); `cache env` prints the lines
that put it in front of rustc with its cache in the cache folder, sized by `build.sccache_max_gib`,
or says it is not installed. It shares third-party crates between checkouts; workspace crates are
compiled with their checkout's paths, so expect misses for those. It does not cache incremental
builds, which is one more reason for `CARGO_INCREMENTAL=0`.

## Making a change

- Work on a branch. For a WP, name it `wp/<ID>-<slug>` and set the WP's status to `doing`, then to
  `review` when you open the pull request.
- Stay in scope: change what the WP names and note anything else you found in the pull request.
- Follow the [rules for every work package](docs/game-engine/build/README.md#rules-for-every-work-package):
  layers, settings, licences, determinism in simulation code, no `unsafe` outside the crates that
  allow it, no secrets, tests that are deterministic, and docs that move with the code.
- Keep the engine generic: no game's names, rules or content in an `euc_*` crate.
- A new third-party crate needs a licence `engine/deny.toml` allows and a
  `[workspace.dependencies]` entry.
- Third-party notices a crate's own files miss go in `engine/licence_texts/<crate>.txt`. Package
  a game with `euc-package ... --licence-texts engine/licence_texts`, so they ship: parry3d's,
  for one, carries the V-HACD BSD-3-Clause notice its crate leaves out.
- `engine/Cargo.lock` is committed. A change that edits a manifest commits the lock change Cargo
  makes with it: a new crate and a new dependency between workspace crates too, not only
  third-party ones. Bump one crate with `cargo update -p <crate>`; a bare `cargo update` is a
  change of its own, made only to refresh dependencies. A change to third-party entries in the lock
  runs cargo-deny (installed, not skipped) and says so in the pull request. Never merge a conflict
  in `Cargo.lock` by hand: from `engine/`, take `main`'s lock (`git checkout origin/main --
  Cargo.lock`) and run `cargo metadata` to add the branch's changes back. Never hand-edit it.
  One exception, when `cargo update -p` also moves packages that have nothing to do with a security
  fix: delete the whole `[[package]]` blocks of the packages to be fixed and run `cargo metadata`
  online, so that Cargo writes them again and moves nothing else. It needs no ruling when the bump
  fixes a published advisory, every version is a patch of a recorded line, the diff touches only the
  packages the pull request names, Cargo picks no later version than the fix needs, and
  `cargo metadata --locked` passes; otherwise ask for one (`reviews/rustsec-2026-0752-ruling.md`).
- A new third-party version in the lock is recorded in `engine/supply-chain/` in the same change, or
  `xtask ci` fails. From `engine/`, with the version the lock now has:

  ```bash
  cargo vet add-exemption <crate> <version> --criteria safe-to-deploy --notes "patch: <reason>"
  cargo vet prune
  cargo run -p xtask -- check-supply-chain
  cargo vet --locked --frozen
  ```

  Use `safe-to-run` for a crate only dev-dependencies reach. `patch:` is for a later patch of a
  recorded major and minor version; give the version's publish date in the pull request (at least 7
  days old, unless it fixes a published advisory). A new major or minor version, any new `0.0.z`, or
  stronger criteria needs `line: reviews/<file>.md`, and a crate new to the engine needs
  `new: reviews/<file>.md`: a ruling in that file that contains `<crate> <version>` for each one. An
  exemption records that nobody audited the version; only a person who did an audit adds one to
  `audits.toml`. A review file the store names stays in the repository, and a `line:` or `new:`
  exemption stays while a `patch:` one relies on it: when `cargo vet prune` removes one that is
  still needed, put it back. Never edit `baseline.txt`. The policy is AGENTS.md's table and
  `reviews/build48-ruling.md`.

## Checks

From `engine/`:

```bash
cargo run -p xtask -- ci
```

It stops at the first failure: the lockfile check (the lock is tracked and is the one Cargo
resolves), format, clippy with warnings as errors, every test, the `forest_dense` foliage gate
in release (TERR-34: half a minute once built), the determinism double run, the layer, server, settings, build plan, provenance and budgets checks, cargo-deny, the supply chain check (every
third-party version is recorded in `engine/supply-chain/` as the policy allows; it needs no tool) and
cargo-vet, offline. A missing cargo-deny or cargo-vet, or one older than 0.20 or 0.10.5, fails the run. On a machine that cannot have it, or cannot
reach the advisory database, `cargo run -p xtask -- ci --allow-missing deny` skips that step
(`--allow-missing vet` for cargo-vet); the report records it as skipped and the last line names it, as in
`ci ok (skipped: cargo deny, not installed)`. Say so in the pull request. A run of another
pipeline (`--pipeline ci/nightly.ron`) names it on the same line, as in `ci ok (pipeline
ci.nightly)` or `ci ok (pipeline ci.nightly; skipped: ...)`; the default pipeline's line with
nothing skipped is exactly `ci ok`. On a validation layer older than 1.4.304 the tests run one
at a time and the line says why, as in `ci ok (tests serial: validation layer 1.3.275 <
1.4.304)`: nothing is skipped, so the run counts as a pass, but say it in the pull request.

Before a merge, run `cargo run -p xtask -- ci --affected --test-jobs 4` after `git fetch origin main`.
It runs every step, but the main test step only for the crates the change can reach (BUILD-51), and
its last line says so, as in `ci ok (tested 18 of 121 crates since origin/main)`.
`cargo run -p xtask -- affected` lists them. A change reaches the crate it is in, everything built
on it, the crates whose tests use one of those, and the crates whose sources name the changed file
or a folder it is in. A change to the toolchain, `engine/.cargo`, `engine/ci/`
or the files that choose what to check gets every test. The full `cargo run -p xtask -- ci
--test-jobs 4` runs once a day on `main`: Claude's scheduled task "Daily full check" in the engine's
project runs it at 18:17 UTC, and adds the commit and the run's last line to
`daily-full-check/log.md` in the project's files. What it finds broken is fixed or reverted within
the day.

`--test-jobs <N>` runs N of the main test step's programs at a time instead of one (BUILD-51): the
same programs and tests, and the line says `test programs at once: N`. Use the number of cores, at
most 4 on 16 GB of memory. Do not use it on a validation layer at 1.4.304 or later yet
(`reviews/validation-layer-ruling.md`).

Debug builds optimise the physics crates (BUILD-52) and `euc_nav` and `euc_population` (BUILD-54), so a
build after a change to `euc_physics` takes about 2 CPU minutes more, and one of all of
`euc_population`'s tests 3. For one short test turn it off, with one option for each crate that you
change:

```bash
cargo test --config 'profile.dev.package.euc_physics.opt-level=0' -p euc_physics --test step
```

In a cloud container or on a small disk: export `CARGO_INCREMENTAL=0 CARGO_PROFILE_DEV_DEBUG=0
CARGO_PROFILE_TEST_DEBUG=0` and delete `engine/target` before a full run, or the disk fills
part way; run `git fetch origin main` first, because the Miri step compares against
`origin/main` and a stale ref makes it think `euc_memory` changed (in a shallow clone, run
`git fetch --unshallow origin main` instead: the provenance check reads main's history back to
the base in `reviews/direct-commits.ron`); and stage `engine/Cargo.lock`
first when a manifest changed, because the lockfile check fails when the lock differs from the
staged one. A full run takes about an hour on four cores. A run on a clean tree records the
steps that pass; if the container restarts part way, `cargo run -p xtask -- ci --resume` at the
same commit runs only the steps that had not passed (`--resume-from-stage <name>` names where to
start), and its last line says it was resumed. Say so in the pull request. GitHub Actions does not run on pull requests here, so say in
the pull request that `xtask ci` passed and on which system.

## Pull requests

Title a WP's pull request `<ID> <title>`. In the description, list what you built, the commands you
ran and their results, anything you could not do, and anything outside scope you noticed. A
maintainer reviews it against the WP's **Review** list and the standard review in the build plan,
merges it, and marks the WP `done`.

## Licence of contributions

Eucalyptus is licensed under MIT OR Apache-2.0. Unless you explicitly state otherwise, any
contribution intentionally submitted for inclusion in the project by you, as defined in the
Apache-2.0 licence, shall be dual licensed as above, without any additional terms or conditions.
