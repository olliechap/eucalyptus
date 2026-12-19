# PR #1115 (WTHR-09): Tracy's `dlclose` override keeps every plugin mapped

Decision Maker for Ollie (delegated while he is away), 2026-12-19. Supersedes
`reviews/wthr09-plugin-reload-ruling-2026-12-19.md` where the two differ. Branch
`claude/wthr-09` at `b106487b7`; main at `af285b03d`. Question from the merging agent:
issue comment 7865982949.

## Ruling: Tracy's C++ client goes behind an `euc_diagnostics` feature, `tracy`, off by default

The workspace's `tracy-client` line turns on no features. `euc_diagnostics` gains a feature
`tracy` that turns on `enable`, `ondemand`, `only-localhost` and `manual-lifetime`. No engine
crate turns it on. A profiling build turns it on with `--features euc_diagnostics/tracy` (or a
game feature that forwards to it). Without it, every Tracy call in `TracyProfiler` is a no-op;
its own events, `trace.json` and captures are unchanged. The edge `euc_weather → euc_world`
and `euc_script → euc_weather` stay. Directions 2, 3 and 4 and the `RTLD_NEXT` workaround are
declined.

The earlier ruling's `manual-lifetime` is kept, but moves from the workspace line into the
`tracy` feature. Its fixture guard (`euc_diagnostics` in the fixture plugin) is kept with new
text.

## What I checked

- **The override.** `tracy-client-sys` 0.30.1 (in `Cargo.lock`) and 0.31.0 (the latest on
  crates.io, 2026-11-27) both compile `tracy/TracyClient.cpp`, which includes
  `client/TracyOverride.cpp`. That file defines `extern "C" int dlclose(void*) { return 0; }`
  under `#ifdef TRACY_ENABLE` and `#ifdef __linux__`, with no other guard. Upstream Tracy
  `master` has the same file. `build.rs` compiles nothing without the crate's `enable` feature,
  and no other feature or define skips the file. `TRACY_CLIENT_SYS_CXXFLAGS` can only add flags.
- **The host.** With the PR's tree and today's workspace line,
  `nm -D target/debug/examples/plugin_host` shows `T dlclose`. Without `enable`, it shows
  `U dlclose@GLIBC_2.34`.
- **The fix, measured on `claude/wthr-09`.** I made two changes: the workspace line without
  features, and `tracy = [enable, ondemand, only-localhost, manual-lifetime]` on
  `euc_diagnostics`. Results:
  - `cargo test -p euc_script --test plugin_reload`: 9 passed.
  - Bite: with `default = ["tracy"]` added to `euc_diagnostics`, the same 4 tests fail again,
    and `plugin_host` exports `T dlclose`.
  - `cargo test -p euc_diagnostics --lib`: 68 passed. With `--features tracy`: 68 passed.
- **Tracy still works where it is turned on.** I used a throwaway probe test. With
  `--features tracy`:
  - Nothing listened on `127.0.0.1:8086` before `TracyProfiler::new()`, and Tracy's listener
    answered after it.
  - The test binary defines `___tracy_startup_profiler` and `dlclose`.

  Without the feature, nothing listens.
- **Nothing in the workspace needs Tracy on.** The only callers of `TracyProfiler::new` are
  tests (`euc_diagnostics`, `euc_rhi`'s `gpu.rs` and `cts/timestamps.rs`) and `frame_tax_ns`.
  No client installs a profiler, and `diag.capture` is not live (DIAG-07's "Still open").
  `tracy-client` without `enable` reports `is_running() == true` and makes no-op spans and GPU
  contexts, which is how the wasm32 build already works.
  `cargo tree --workspace -e features -i tracy-client-sys` turns on no `enable`.
- **Feature unification cannot reach the test.** `plugin_reload` builds the host and fixture
  in a nested `cargo build -p euc_script -p script_fixture_plugin`. So only a normal dependency
  in that graph could turn `tracy` on, and none may.

## Why this, and not the others

- **It removes the cause wherever the host is built.** The hosts that matter, a game's client
  and the studio, live in other repositories. A `[patch]`, a vendored `tracy-client-sys`, or
  `.cargo/config` flags (direction 3) apply only in this workspace. They would leave every game
  host with a `dlclose` that does nothing, and they add a C++ fork to maintain.
- **`RTLD_NEXT` in `DynLib` is declined.** It does work: `into_raw` the libloading handle, then
  call glibc's `dlclose` found by `dlsym(RTLD_NEXT, "dlclose")`. But:
  - It fixes only our own unloads. Every other `dlclose` in the process (the Vulkan loader and
    ICDs, audio back ends, SDL) stays a no-op.
  - It defeats an override Tracy made on purpose. Tracy keeps pointers into loaded images
    (static source locations, its ELF range cache) and may read them after an unmap.
  - It adds unsafe FFI to `euc_platform` to work around a dependency choice.
- **Direction 2 only hides it.** Any game links `euc_world`, so its host would still never
  unmap.
- **Direction 4 is wrong.** It would make a test pass by checking for the bug.
- **The spec already wants this.** Tracy is "Tracy behind our API", with the helper thread
  running "only while `diag.capture` is set". DIAG-17 named a `tracy` feature as its fallback.
- **Cost accepted.**
  - A profiling build gives up plugin unmapping on Linux: each reload leaks its image, but
    still runs the new build, because each build loads from a path of its own.
  - Plain dev builds lose Tracy until the developer passes the feature. Those builds also stop
    compiling Tracy's C++.

## Not decided here

- **`tracy` is not added to `DEV_ONLY_FEATURES`.** A profile capture of a release build is a
  legitimate use. Whether a shipped build may keep it is DIAG-17's or a later shipping
  review's to decide.
- **One profiler per process when a plugin also links Tracy.** That stays DIAG-17, still
  `todo`.

## Changes on `claude/wthr-09` (merge current `origin/main` first)

A probe diff of steps 1 and 2 is at `/tmp/rulings/wthr09-tracy-feature-probe.diff` in the
Decision Maker's container. It is for reference only; the text below is what counts.

1. **`engine/Cargo.toml`.** Replace the `tracy-client` line, and the `manual-lifetime` line and
   comment if the earlier patch is applied, with:
   ```toml
   # Features only through euc_diagnostics' `tracy` feature, off by default: on Linux Tracy's
   # client makes `dlclose` a no-op in any process that links it
   # (reviews/wthr09-dlclose-ruling-2026-12-19.md).
   tracy-client = { version = "0.19", default-features = false }
   ```
   `Cargo.lock` does not change.
2. **`engine/crates/core/euc_diagnostics/Cargo.toml`.**
   - Under `[features]`, after `debuginfo`, add:
     ```toml
     # Tracy's C++ client, for profiling builds (`--features euc_diagnostics/tracy`); no engine
     # crate turns it on. On Linux it makes `dlclose` a no-op process-wide, so a host built with it
     # never unmaps a plugin. `manual-lifetime` starts the profiler and its helper thread on the
     # first `TracyProfiler::new`, never at load. Native only. Without it every Tracy call does
     # nothing (reviews/wthr09-dlclose-ruling-2026-12-19.md).
     tracy = ["tracy-client/enable", "tracy-client/ondemand", "tracy-client/only-localhost", "tracy-client/manual-lifetime"]
     ```
   - Replace the two target tables, and their comment, with one line in `[dependencies]`:
     ```toml
     # Tracy's calls do nothing without the `tracy` feature; a browser build (wasm32) never turns it on.
     tracy-client = { workspace = true }
     ```
   - Add:
     ```toml
     [[test]]
     name = "tracy"
     required-features = ["tracy"]
     ```
3. **`engine/crates/core/euc_diagnostics/src/kernel.rs`, the `TracyProfiler` doc.** After
   "Tracy types stay inside this crate.", add: "Tracy itself is on only with this crate's
   `tracy` feature. With it, Tracy's client and its helper thread start here, on the first
   `new`, and on Linux the process's `dlclose` does nothing. Without it every Tracy call is a
   no-op, and the events and `trace.json` are the same." If the earlier patch is applied,
   replace its sentence with this one.
4. **New `engine/crates/core/euc_diagnostics/tests/tracy.rs`.**
   - Module doc: "Tracy's C++ client with the `tracy` feature
     (reviews/wthr09-dlclose-ruling-2026-12-19.md)."
   - One test, `tracy_starts_on_the_first_profiler_and_not_at_load`:
     - `assert!(!tracy_client::Client::is_running(), "Tracy started at load")`.
     - `let profiler = euc_diagnostics::TracyProfiler::new();`, then
       `assert!(profiler.client_running())`.
     - `profiler.job("euc.test.tracy", || {})`, then
       `assert!(profiler.tracy_capture().contains("euc.test.tracy"))`.

   Keep it the file's only test, so nothing else in that process starts the client first.
5. **`engine/ci/pre-merge.ron`.** After the `clippy telemetry debuginfo` step, add:
   ```ron
   // Tracy's C++ client compiles only with diagnostics' `tracy` feature, which no workspace crate
   // turns on (reviews/wthr09-dlclose-ruling-2026-12-19.md).
   (name: "clippy diagnostics tracy", step: Cargo(["clippy", "-p", "euc_diagnostics", "--features", "tracy", "--all-targets", "--", "-D", "warnings"])),
   ```
   After the `test telemetry debuginfo` step, add:
   ```ron
   // The same, tested: the profiler's tests with Tracy's client linked, and the client starting on the first profiler.
   (name: "test diagnostics tracy", step: Cargo(["test", "-p", "euc_diagnostics", "--features", "tracy", "--lib", "--test", "tracy"])),
   ```
6. **The fixture plugin.** Keep the earlier patch's guard: `euc_diagnostics` in
   `fixtures/plugin/Cargo.toml` and `use euc_diagnostics as _;`.
   - Make its Cargo comment: "Linked as every game links it, so the unload checks cover
     diagnostics (reviews/wthr09-dlclose-ruling-2026-12-19.md)."
   - Replace the doc sentence that begins "It links no replication" (or the earlier patch's
     replacement) with: "It links `euc_diagnostics`, as a game does, with Tracy's C++ client off:
     a host built with diagnostics' `tracy` feature makes `dlclose` a no-op on Linux and unmaps
     no library."
7. **Docs.**
   - **`docs/game-engine/modules/core/diagnostics.md`.**
     - In Implementation status, after the `TracyProfiler` description, add: "Tracy's C++
       client is behind the crate's `tracy` feature, off by default, for profiling builds
       (`--features euc_diagnostics/tracy`). On Linux it makes `dlclose` a no-op in the whole
       process, so a host built with it never unmaps a plugin library. With it the client uses
       `manual-lifetime`: it and its helper thread start on the first `TracyProfiler::new`,
       never at load. Without it Tracy calls do nothing, and events and `trace.json` are the
       same (reviews/wthr09-dlclose-ruling-2026-12-19.md)." This replaces the earlier patch's
       sentence.
     - In How it works, write: "The Tracy client library, in a build with the `tracy` feature,
       starts its own helper thread when a `TracyProfiler` is made, inside that dependency; we
       do not."
     - In Risks, add a bullet: "**Tracy's `dlclose`.** Tracy's client (tracy-client-sys
       0.30/0.31) defines `dlclose` as a no-op on Linux, process-wide. Mitigation: the `tracy`
       feature is off by default and no engine crate turns it on. A profiling build that turns
       it on gives up plugin unmapping, and each reload leaks its image."
   - **`docs/game-engine/build/world/time-weather.md`, WTHR-09's Built list.** Add: "**Tracy
     and `dlclose`.** Linking `euc_world` put Tracy's C++ client into `euc_script`'s plugin
     host, and on Linux that client makes `dlclose` a no-op, so no plugin was unmapped. Tracy
     is now behind `euc_diagnostics`' `tracy` feature, off by default, with `manual-lifetime`
     (reviews/wthr09-dlclose-ruling-2026-12-19.md)." This replaces the earlier patch's bullet.
   - **`docs/game-engine/build/core/diagnostics.md`, DIAG-17.** Under Scope, add: "**Note
     (Decision Maker, 2026-12-19, reviews/wthr09-dlclose-ruling-2026-12-19.md).** The measured
     causes differ from the ones above. Without `manual-lifetime`, a plugin's own Tracy copy
     registered thread-local destructors at load. And a host that links Tracy's client has
     `dlclose` as a no-op on Linux. WTHR-09 put Tracy behind diagnostics' `tracy` feature, off
     by default, with `manual-lifetime`, so a fixture that links `euc_diagnostics` unloads.
     Items 2 to 4 still stand for a build with `tracy` on." The status stays `todo`.
   - **`docs/game-engine/build/ai-tooling/verification.md`, VER-23's DIAG-05 person check.**
     After "a client that installs `TracyProfiler`", add "(built with
     `--features euc_diagnostics/tracy`)".
   - **`progress.md`, the Diagnostics row (module 7).** Change "Tracy spans" to "Tracy spans
     (behind the `tracy` feature, off by default)".
   - **`reviews/`.** Check in this ruling as `reviews/wthr09-dlclose-ruling-2026-12-19.md`. Check
     in the earlier one as `reviews/wthr09-plugin-reload-ruling-2026-12-19.md`, with this line
     under its byline: "Superseded in part by reviews/wthr09-dlclose-ruling-2026-12-19.md:
     `manual-lifetime` moves into euc_diagnostics' off-by-default `tracy` feature."
8. **Verify (Linux).** Record the logs in the PR.
   - `cargo test -p euc_script --test plugin_reload`: 9 of 9 must pass.
     `nm -D target/debug/examples/plugin_host | grep -w dlclose` must show `U dlclose@GLIBC…`,
     not `T`.
   - **Bite check.** Add `default = ["tracy"]` to `euc_diagnostics`' `[features]`. The same 4
     tests must fail with "still mapped after it was unloaded", and `plugin_host` must show
     `T dlclose`. Then revert.
   - **Tracy still works.**
     - `cargo test -p euc_diagnostics --features tracy --lib --test tracy` must pass.
     - `cargo test -p euc_diagnostics` (without the feature) must pass.
     - `cargo clippy -p euc_diagnostics --features tracy --all-targets -- -D warnings` must be
       clean.
   - Then run the full `cargo run -p xtask -- ci`. Its feature-tests check must accept the new
     `[[test]]`.
