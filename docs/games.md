# Games in their own repositories

A game built on Eucalyptus lives in its own repository and depends on the engine's crates by git.
It never forks an `euc_*` crate. This page says how to set that up. The studio's repository is the
working example: its root `Cargo.toml` pins the engine this way.

## Depend on the engine

Pin one engine commit in the game's `[workspace.dependencies]`, one line per engine crate the game
uses:

```toml
[workspace.dependencies]
euc_client = { git = "https://github.com/olliechap/eucalyptus", rev = "<engine commit>" }
euc_math = { git = "https://github.com/olliechap/eucalyptus", rev = "<engine commit>" }
```

Each member crate then names them with `euc_client = { workspace = true }`. Use the same `rev` on
every line, so the game builds against one engine.

Cargo finds a package by name anywhere in a git repository (the Cargo book, "Specifying
dependencies from git repositories"). That is why the crates resolve from `engine/crates/...`
with no manifest at the repository root, and there will not be one.

To move to a newer engine, change the `rev` on every line and run `cargo update`. Read the
engine's `progress.md` and the build specs of the modules the game uses to see what changed.

## Toolchain

Copy the engine's `engine/rust-toolchain.toml` into the game's repository root, so both build with
the same Rust (1.99 today). The engine's crates declare `rust-version = "1.99"`, so an older
toolchain fails with a message that names the version it needs, not with a compile error deep in
a dependency.

## While the engine repository is private

These steps are temporary. They go away if the engine repository is made public.

1. Cargo's built-in git does not apply git's `insteadOf` rewrites or credential helpers, so the
   game tells Cargo to fetch with the git command line. Put this in the game's
   `.cargo/config.toml`:

   ```toml
   [net]
   git-fetch-with-cli = true
   ```

2. Give git a read-only credential for the engine repository through git's own configuration: a
   credential helper, or an `insteadOf` rewrite in your global git config that reads the token
   from an environment variable. The token stays in your environment and your git config. Never
   write it into the game's repository, and never print it.
3. The game's CI does the same with the token from a repository secret.

## System packages

The engine's native crates need a C and C++ compiler. CMake (3.16 or later) builds libopus, the
audio codec. On Debian or Ubuntu the engine also needs the packages
[`CONTRIBUTING.md`](../CONTRIBUTING.md) lists:

```bash
sudo apt-get install pkg-config cmake libudev-dev libasound2-dev libxkbcommon-dev libwayland-dev \
  libxkbcommon-x11-0 mesa-vulkan-drivers
```

Mesa's lavapipe (`mesa-vulkan-drivers`) is a software Vulkan device. It is enough for headless
GPU tests and offscreen screenshots on a machine without a GPU. Windows and macOS need what
`CONTRIBUTING.md` lists for them.

## 2D games

A 2D game leaves out the 3D world: it depends on `euc_client` with `default-features = false`,
and its client then links the canvas, the UI, input, sound and settings, and no characters,
materials, lighting, sky, particles or physics (KERN-16). Such a client refuses the 3D pipelines
at start with an error that names the `world` feature.

```toml
euc_client = { git = "https://github.com/olliechap/eucalyptus", rev = "<engine commit>", default-features = false }
```

Cargo unifies features across a workspace. If any member of the game's workspace enables
`euc_client`'s defaults, every member gets them, so keep `default-features = false` on every edge
to `euc_client`.

A game that never plays Opus will also be able to build without libopus and CMake once AUD-12
lands; this section will then show how.

## Engine changes a game needs

A game records the engine changes it needs in its own `docs/engine-improvements.md`. Each note
says what the game needed, what it did instead, and what the engine could offer. The engine's
build plan takes them from there.
