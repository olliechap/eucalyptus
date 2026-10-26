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

Install [rustup](https://rustup.rs/); `rust-toolchain.toml` pins Rust 1.99 with rustfmt and clippy.
On Debian or Ubuntu, the engine also needs:

```bash
sudo apt-get install pkg-config cmake libudev-dev libasound2-dev libxkbcommon-dev libwayland-dev \
  libxkbcommon-x11-0 mesa-vulkan-drivers
```

`libudev-dev` and `libasound2-dev` build the gamepad and audio backends; `cmake` (3.16 or later)
builds libopus, the audio codec; `mesa-vulkan-drivers` gives GPU tests a software Vulkan device on
machines without a GPU. Windows needs the usual Rust linker (Visual Studio's C++ build tools) and
CMake on `PATH` (the "C++ CMake tools for Windows" component or cmake.org's installer). macOS needs
the Xcode command line tools and CMake (`brew install cmake`).

Build output goes to `engine/target/`. If the repository sits in a synced folder (OneDrive,
Dropbox), point `CARGO_TARGET_DIR` outside it. `CARGO_PROFILE_DEV_DEBUG=0` and
`CARGO_INCREMENTAL=0` keep the target folder small.

Claude Code cloud sessions run `.claude/hooks/session-start.sh` when they start. It installs the
packages above and the cargo-deny the workflow pins, writes a `~/.cargo/config.toml` that keeps
`xtask ci` inside the session's disk (line-table debug info, none for third-party crates, no
incremental caches), and builds what `xtask ci` builds in the background, with its log in
`engine/target/prewarm.log`. `EUC_NO_PREWARM=1` skips that build. It does nothing on a local
machine.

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

## Checks

From `engine/`:

```bash
cargo run -p xtask -- ci
```

It stops at the first failure: format, clippy with warnings as errors, every test, the determinism
double run, the layer, server, settings and build plan checks, and cargo-deny when it is installed
(`cargo install cargo-deny --locked`). GitHub Actions does not run on pull requests here, so say in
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
