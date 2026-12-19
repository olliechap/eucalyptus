# PR #1115 (WTHR-09): plugin libraries stay mapped once euc_weather links euc_world

Decision Maker, 2026-12-19. This is a delegated ruling made while the owner is away.
PR head `aab0bc1d6` (`claude/wthr-09`), base `main` at `ff383f20d`.

Superseded in part by reviews/wthr09-dlclose-ruling-2026-12-19.md: `manual-lifetime` moves into euc_diagnostics' off-by-default `tracy` feature.

## Ruling: fix the root cause on the PR branch: Tracy starts on `Client::start`, not at load

The edge `("euc_weather", "euc_world")` stays, and so does `euc_script`'s dependency on
`euc_weather`. Options (a), (b) and (c) are all declined.

The workspace's `tracy-client` turns on `manual-lifetime`. After that, Tracy's C++ profiler is
built only when `TracyProfiler::new` calls `Client::start()`, and never as a side effect of
loading a binary or a library. This change and a regression guard in the fixture plugin go on
`claude/wthr-09`, so the PR stays the one change that brings the new link and the fix together.

## What I checked

- **The new link.** `cargo tree -p script_fixture_plugin -i tracy-client` on the PR branch:
  `tracy-client ← euc_diagnostics ← euc_world ← euc_weather ← euc_script ← script_fixture_plugin`.
  On main, neither `euc_diagnostics` nor `tracy-client` is in `euc_script`'s tree.
- **The libraries the failing runs left behind.** Each `/tmp/euc_plugin_*_<pid>/fixture_1.so`
  is a library built from the merged tree. Each one holds 974 Tracy symbols, among them
  `tracy::s_profiler` (a static `Profiler`) and the non-manual `GetProfiler…_ML0…`. They also
  import `pthread_create` and `__cxa_thread_atexit_impl`. Main's
  `target/debug/libscript_fixture_plugin.so` holds 0 Tracy symbols. Both have the `STATIC_TLS`
  flag, and main's still unloads, so static TLS is not the cause.
- **The cause.** `tracy-client` 0.19 / `tracy-client-sys` 0.31, built without `manual-lifetime`,
  constructs `s_profiler` from `.init_array` (`init_order(105)`). The constructor starts Tracy's
  worker thread and registers C++ `thread_local` destructors. glibc will not unmap a DSO while
  thread-local destructors that it registered are still pending. So any library that links the
  Tracy object keeps itself mapped from the moment it is loaded. Nothing in `euc_world` has to
  run for this to happen.
- **An isolated repro** (`cdylib` with only `tracy-client` at the workspace's features; dlopen,
  dlclose, then `RTLD_NOLOAD`):
  - Workspace features: `running True, mapped after dlclose True`.
  - With `manual-lifetime` added: `running False, mapped after dlclose False`.
- **The feature itself.** `manual-lifetime` defines `TRACY_MANUAL_LIFETIME`, and that implies
  `TRACY_DELAYED_INIT` (`TracyMangle.hpp`). Under it the profiler data is allocated by
  `StartupProfiler`, which `Client::start()` calls.
- **Who uses Tracy.** The only user is `euc_diagnostics/src/kernel.rs`. `TracyProfiler::new` already calls
  `tracy_client::Client::start()`, and every span and GPU context goes through that client. The
  test `assert!(hooks.client_running())` runs after `new`, so it still holds.

## Why not (a), (b) or (c)

- **The bug is not weather's.** It belongs to any plugin that links `euc_diagnostics`, and so to
  any real game. A game is a plugin crate, and it will link `euc_world`, replication or
  diagnostics. The fixture's doc already avoids replication "because it links Tracy's C++
  runtime" (SCRIPT-32a). Options (a) to (c) would only hide the bug from one fixture.
- **The plugin rule.** The scripting spec says a `GamePlugin` starts no thread that outlives
  `unregister`. Tracy at load breaks that before `register` even runs.
- **The diagnostics spec.** Its Risks section says Tracy's helper thread "runs only while
  `diag.capture` is set". Today every process that links diagnostics starts that thread and
  opens Tracy's localhost listener at load, dedicated servers and tests included. The fix brings
  the code into line with the spec.
- **(c) would also cost a feature.** It drops the script binding to `euc_weather::wind::speed`.

## Cost accepted

The process never calls `___tracy_shutdown_profiler`. That function is `unsafe`, and
`euc_diagnostics` forbids unsafe code. So at exit, a connected Tracy GUI may miss the last
moments of a session. That is a development tool losing its tail, not a correctness issue.

The Tracy GUI person check stays with VER-23 as before.

## Changes on `claude/wthr-09`

1. **`engine/Cargo.toml`, the `tracy-client` line.** Add `"manual-lifetime"` to its features,
   giving `["enable", "ondemand", "only-localhost", "manual-lifetime"]`. Put this comment above
   the line: "Tracy's profiler starts in `Client::start()` (`TracyProfiler::new`), not at load:
   a library that links it must still unload (plugin hot reload; reviews/wthr09-plugin-reload-ruling-2026-12-19.md)."
   Do not change the wasm32 line in `euc_diagnostics`. `Cargo.lock` does not change.
2. **`engine/crates/core/euc_diagnostics/src/kernel.rs`, the `TracyProfiler` doc.** Add one
   sentence: "Tracy's client and its helper thread start here, on the first `new`; a process or
   plugin library that never makes one starts no Tracy thread."
3. **The fixture plugin as a regression guard.** In
   `engine/crates/gameplay/euc_script/fixtures/plugin/Cargo.toml`, add
   `euc_diagnostics = { workspace = true }` with the comment "Linked as every game links it, so
   the unload checks cover Tracy's client (reviews/wthr09-plugin-reload-ruling-2026-12-19.md)."
   In `src/lib.rs`, add `use euc_diagnostics as _;`.
4. **The fixture's doc text.** In `src/lib.rs`, replace the sentence that begins "It links no
   replication" with: "It links `euc_diagnostics` and so Tracy's client, which starts only on
   `Client::start()`, so the library still unmaps after `dlclose`."
5. **The docs.**
   - In `docs/game-engine/modules/core/diagnostics.md`, add a sentence after the `TracyProfiler`
     description in Implementation status: "Tracy's client is built with `manual-lifetime`: it
     and its helper thread start on the first `TracyProfiler::new`, never at load, so a plugin
     library that links diagnostics unloads (reviews/wthr09-plugin-reload-ruling-2026-12-19.md)."
   - In the same file's How it works, change "The Tracy client library starts its own helper
     thread" to "The Tracy client library starts its own helper thread when a `TracyProfiler` is
     made".
   - In `docs/game-engine/build/world/time-weather.md`, add a bullet to WTHR-09's Built list:
     "**Tracy at load.** Linking `euc_world` put Tracy's load-time profiler into every script
     plugin, which kept it mapped after `dlclose`; the workspace's `tracy-client` now uses
     `manual-lifetime` (reviews/wthr09-plugin-reload-ruling-2026-12-19.md)."
   - Check this ruling in at `reviews/wthr09-plugin-reload-ruling-2026-12-19.md`.
6. **Verify on the PR branch merged with current main:**
   - Run `cargo test -p euc_script --test plugin_reload`: all 9 must pass on Linux.
   - Run `cargo test -p euc_diagnostics`.
   - Then run the full `cargo run -p xtask -- ci`.
   - Bite check: with step 1 reverted, the 4 unload tests must fail again.
   - Record the logs in the PR.

   If the reload tests still fail after step 1, do not fall back to (a), (b) or (c). Run
   `readelf -sW` on the copied `fixture_1.so` and report which `.init_array`, thread or
   `thread_local` owner remains, then come back to the Decision Maker.
