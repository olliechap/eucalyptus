# UI-28 ruling: Linux screen readers wait for one answer from Ollie

**Answered: yes.** Ollie, 2026-12-23, chose "Allow this one exception" on the decision card "Allow AccessKit's async D-Bus library in Linux clients, for screen readers?" (project thread, decision cmsg_01Kt3dtgnBRTShQ7WAzorLrEJLBNfL7xydj55WxbiVxZSN). The card's terms: clients only, never servers or tokio, and `check-server` refuses any other path. It did not mention zbus's own `zruntime`, so a later AccessKit release that moves to it needs a new answer. "The package, if he says yes" below is therefore binding; "Do now" is not needed.

Decision Maker for Ollie (delegated), 2026-12-23. **Model: this ruling was made by Claude Opus 5.6 (`claude-opus-5-6`).** Ollie's instruction names Opus 5.5 at high effort; this session could not select that model, and I cannot see or confirm the effort level I ran at. If he wants this made by the model he named, treat it as a draft.

Read at origin/main `8e78c65`: AGENTS.md; build README "Rules for every work package", §7.2 and §8.2; UI-12, UI-28; reviews/ui12-ruling.md; `euc_platform::a11y`; `deny.toml`; `xtask/src/server.rs` (`check_async_runtime`, `NO_ASYNC_RUNTIME`); KERNEL-D8; web-play.md "Decisions it touches"; BUILD-31's answered check. Upstream sources read: `accesskit_unix` 0.24.2, `zbus` 6.8.0. Probes built and run in /tmp.

## Decision

**UI-28 does not start. Its status becomes `blocked: decision`, naming the question below.** There is no upstream blocking backend, and every sound route needs either a change to the project's no-async-runtime rule or a reading of it that Ollie has kept for himself. Nothing else waits on UI-28; Windows and macOS are unaffected, and Linux behaves exactly as today.

**Is amending the rule within my delegation? No.**
- The rule is not a default I was left to fill in. AGENTS.md states it as policy and names `async-executor`, the crate this needs, and says `xtask check-server` enforces it. An exception here loosens a guard; it does not choose a design inside one.
- The list of things I may not decide (new licence, payment, outside account) limits what I was handed. It is not a grant over standing project rules.
- Ollie has answered the scope of this same rule himself: whether `wasm-bindgen-futures` counts went to him and he ruled on 2026-12-01 (web-play.md; BUILD-31). The same kind of question should go the same way.
- Waiting costs little: no shipped feature regresses, and the change is easy to add later.

## What I found today

| Fact | Evidence |
|---|---|
| `accesskit_unix` 0.24.2 (2026-12-06) has two backends only: `async-io` (default, `async-executor`) and `tokio`. No blocking one. | Its manifest and `src/executor.rs` |
| The next release (0.25.0, release PR AccessKit#893, open, last pushed 2026-12-21) does not change that. | PR text |
| zbus 6 (6.8.0, 2026-12-19) dropped `async-io` and `async-executor` for its own `zruntime`, driven by the thread inside `block_on`. Its default tree holds none of the four names in `NO_ASYNC_RUNTIME`. | `cargo tree` on a probe |
| AccessKit's move to zbus 6 is asked for (AccessKit#881, 2026-12-01) and is in their Backlog: no assignee, no branch, no PR. `atspi` 0.30 is still on zbus 5. | Issue page; crates.io index |
| The cost is not "one D-Bus thread", as the WP says. It is **three extra threads**: AccessKit's own, `async-io`'s reactor and one `blocking` pool thread. The pool can grow. | Probe under `dbus-run-session`, no assistive tech on |
| They sleep. Between 1 s and 7 s idle, AccessKit's thread and the reactor made no context switch, and the `blocking` thread made 12. | Same probe, `/proc/self/task` |
| It adds 43 crates to the lock. Every licence in the tree is one `deny.toml` already allows, so there is **no licence question**. | `cargo metadata` against `engine/Cargo.lock` |
| `accesskit_atspi_common` 0.21.2 (all of AccessKit's AT-SPI logic, no transport) builds with no zbus and no runtime. | Probe build |

## Routes considered

1. **`accesskit_unix` with a narrow exception.** Technically sound: KERNEL-D8's reason is that "a second thread pool fights workers for cores", and these threads sleep. Needs Ollie. **Recommended if he wants Linux screen readers now.**
2. **Wait for AccessKit on zbus 6.** `check-server` might then pass unamended. But `zruntime` calls itself an async runtime, so letting it through because its name is not on the list would be a loophole. No date upstream.
3. **An engine-owned adapter**: `accesskit_atspi_common` over a blocking D-Bus client (`rustbus` 0.19.3, MIT, last release 2023-08). Needs no exception. Rejected: we would own roughly 2,500 lines (the size of `accesskit_unix`) that AccessKit is still fixing (cache signals #818, a leak on drop #877, and more open), on a dormant library, at size L.
4. **`dbus` 0.9 over libdbus.** Rejected: every Linux build would link a system C library whose own licence is not one `deny.toml` allows.
5. **`tokio` backend.** Rejected: a larger runtime, named by the rule, with no benefit.

## For Ollie

> **May the Linux client link `accesskit_unix`, whose D-Bus connection runs on `async-executor`/`async-io` threads that sleep while no screen reader is in use, as the one exception to "no crate a game client or dedicated server links may link an async runtime"? The exception would cover only what is reached through `accesskit_unix`, on Linux clients, never a server, never tokio.**

My recommendation is yes: players who need Orca have no other way in, and the enforcement below keeps the exception from spreading. If the answer is no, UI-28 becomes `blocked: AccessKit on zbus 6 (AccessKit#881)`, and that upgrade comes back to him as a question about `zruntime`.

**What can be built without the answer:** nothing in UI-28. Menu narration (UI-31) speaks menus on Linux through speech-dispatcher with no D-Bus and no runtime, so blind and low-vision Linux players get something first. It does not replace Orca (no braille, no reading by object).

## The package, if he says yes (binding then; no further design)

1. **Size** M, one PR, depends on UI-12. Copy this ruling and his dated answer into `reviews/ui28-ruling.md`.
2. **Crates.** `euc_platform`: `accesskit_winit` moves to `cfg(any(windows, macos, linux))`; the Linux table adds features `["accesskit_unix", "async-io"]`. Still behind `accessibility`. No new direct dependency. Use the newest AccessKit minor lines at build time for all of `accesskit*` together.
3. **Bridge.** Every `cfg(any(windows, macos))` on `ScreenReaderBridge` gains `linux`, so `SUPPORTED` is true there. No API change; callers stay `cfg`-free. `ui.screen_reader` off means no adapter, so no threads. One adapter per process for the window's life (it leaks on drop, #877).
4. **Enforcement in `xtask/src/server.rs`.**
   - `pub struct RuntimeException { pub runtime: &'static str, pub only_through: &'static str }` and `pub const RUNTIME_EXCEPTIONS: &[RuntimeException] = &[RuntimeException { runtime: "async-executor", only_through: "accesskit_unix" }];`.
   - `check_async_runtime` walks each crate twice: once whole, and once with every `only_through` package **removed from the graph**. A runtime found in the first walk passes only if it is named in an exception, the crate's side is `client`, and it is absent from the second walk. So a second path to `async-executor` (another crate that pulls zbus, say) still fails, and so does `tokio` by any path.
   - `shared` and `server` crates get no exception; `accesskit` stays in `FORBIDDEN`; `check_web_async_runtime` is unchanged.
   - `NO_ASYNC_RUNTIME` gains `"async-io"` and `"zruntime"`, with `async-io` in the exception list, so neither can enter another way.
5. **Enforcement in `deny.toml`.** `accesskit_unix` wrappers `["accesskit_winit"]`; `accesskit_atspi_common` `["accesskit_unix"]`; `atspi` `["accesskit_unix"]`; `zbus`, `async-executor`, `async-io`, `async-process` and `blocking` wrapped to exactly the parents `cargo tree -i` shows under `accesskit_unix`; `accesskit` and `accesskit_consumer` wrappers extended by the two new adapter crates. `[[bans.features]]` denies `tokio` on `accesskit_unix` and `zbus`.
6. **AGENTS.md.** The no-runtime sentence gains: "The one exception is AccessKit's Linux adapter (`accesskit_unix`, `async-executor`/`async-io`), in clients only (Ollie, <date>); `xtask check-server` refuses any other path." The "Screen readers are decided" paragraph drops "banned until UI-28".
7. **Tests.** `xtask`: `the_accesskit_unix_exception_passes_a_client`, `a_second_path_to_async_executor_is_refused`, `tokio_through_accesskit_unix_is_refused`, `a_shared_or_server_crate_gets_no_exception`. `euc_platform/tests/a11y_linux.rs` (feature `accessibility`, Linux, `#[ignore]`, run by hand under `dbus-run-session`): `no_session_bus_is_harmless`.
8. **Settings.** No new key. `ui.screen_reader`'s help becomes "Lets screen readers such as NVDA, VoiceOver and Orca read and use menus. Takes effect at the next start."
9. **Docs.** ui-runtime spec (Implementation status, Still to do, Risks), platform spec (`SUPPORTED`), README §8.2 (a row for the adapter's threads), `docs/guide/ui.md`, `progress.md`.
10. **Done when.** `cargo test -p euc_platform --features accessibility`, `cargo test -p xtask runtime`, `cargo run -p xtask -- check-server`, `check-settings`, `cargo tree -p euc_client -i async-executor` (every path through `accesskit_unix`; paste it in the PR), then `cargo run -p xtask -- ci` with cargo-deny run.
11. **Person checks.** Orca on GNOME (Wayland) and one X11 desktop reads and drives `examples/a11y_menu.rs`: titles, buttons, toggle state, slider value, focus. Frame time in a sample scene with Orca off is unchanged from `ui.screen_reader` off.

## Do now (docs only; put it in the UI-31 PR)

- UI-28's Status: `blocked: decision (Ollie: reviews/ui28-ruling.md)`.
- Its Scope: replace "AccessKit's own D-Bus thread" with "AccessKit's D-Bus threads (three, asleep when idle)", and name AccessKit#881.
- Copy this file to `reviews/ui28-ruling.md`.
- Do not touch `deny.toml`, `server.rs` or AGENTS.md's rule.

**Conflicts.** None with UI-35 or UI-36 while blocked. If approved, it touches `euc_platform/Cargo.toml` and `a11y.rs`; land it after UI-31.

**Sources.** <https://github.com/AccessKit/accesskit/issues/881>, <https://github.com/AccessKit/accesskit/pull/893>, <https://crates.io/crates/accesskit_unix>, <https://crates.io/crates/zbus>, <https://crates.io/crates/rustbus>.
