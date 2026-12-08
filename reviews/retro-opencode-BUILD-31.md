# Retro-review: BUILD-31 (opencode commit 6c0e73967)

Reviewer: senior reviewer for the Decision Maker, 2026-12-08. Verdict and edits:
`reviews/done-sweep/opencode-ruling.md` row 1.

## Scope

- **Commit.** 6c0e73967 "BUILD-31 Browser builds link no TLS and pass the async-runtime check".
  It was a direct commit to main ("Harness: opencode") with no PR and no review at merge. It is
  listed in `reviews/direct-commits.ron` (entry at :35 to :40, `review: None`).
- **Files.**
  - `engine/xtask/src/server.rs` (+557)
  - `engine/xtask/src/main.rs` (+24/-)
  - `engine/xtask/src/web.rs` (+34)
  - `docs/game-engine/build/build-ops/build-system.md`
  - `docs/game-engine/modules/build-ops/build-system.md`
  - `progress.md`
- **Read at.** origin/main 6964c53d. The `engine/` tree is ca9c0e04 at both 356e91b5 and
  6964c53d.
- **Base ci.** The full ci at 356e91b5 (`ci-logs/sweep2/main-356e91b5-ci.log`, "ci ok", no
  skips).
- **Later changes to these files.** 30 later commits touch `server.rs`, `web.rs` or `main.rs`.
  - Most are PRs (#882 to #938).
  - Some are opencode commits:
    - APIPE-37 (7bc6ebb4e, retro-reviewed), which adds `WEB_LEAN` beside BUILD-31's items;
    - PKG-24 (869018f63, retro-reviewed);
    - PLAT-26, AUD-19 and IO-16 (retro-reviewed);
    - MCP-34 (1744ce626, `web.rs` only), still waiting for its own retro-review.
  - None of them removes a line of BUILD-31's functions from `server.rs`.
  - On main, `check_tls` still runs at `web.rs`:192, before anything is built, and
    `check_web` still runs from `main.rs`:393.
  - The base ci covers the result.
- **Spec.** `build-system.md`:1330. Done when: "`cargo test -p xtask`; `cargo run -p xtask --
  check-server` prints the browser line; `cargo run -p xtask -- ci` runs both checks (in its
  'server check' step)."

## Done-when

| Item | Evidence | Met |
|---|---|---|
| `cargo test -p xtask` | Base ci: all six named tests pass, at L16573 (tokio), L16574 (https), L16577 (declaration), L16580 (game), L16596 (cfg) and L16623 (real workspace) | yes |
| `check-server` prints the browser line | Base ci L23378: "… 2 browser builds link no TLS and no async runtime on wasm32 …" | yes |
| ci runs both checks in "server check" | `main.rs` `check_server()` now runs `server::check_server` then `server::check_web`, prints one combined line, and on any error prints both and exits 1. ci's "server check" step is that command (L23377 to L23378). `engine/ci/pre-merge.ron` is unchanged | yes |

## Correctness

- **The native checks are unchanged, as the Review line asks.**
  - `walk`, `active_edges`, `check_server`, `check_async_runtime` and `Metadata` are not edited.
  - The only edit to `NO_ASYNC_RUNTIME` is to its doc comment.
  - The wasm-only exemption on native targets is kept, and each browser build is now checked
    exactly on its own wasm32 resolve.
- **The cfg evaluator** (`web_resolve`, `declared_for`, `target_holds`, `cfg_tokens` and
  `cfg_eval`) handles:
  - `all`, `any` and `not`;
  - bare names and `name = "value"`;
  - bare triples, compared with `WEB_TARGET`.
  A cfg the target does not set is false, which is how Cargo decides it. Input that does not
  parse counts as holding (`Some(..) if at == len`, otherwise `true`), so the check errs toward
  following an edge, which is the safe direction for a ban. The parser cannot loop forever:
  - an exhausted token stream returns `None` through `tokens.get(*at)?`;
  - `not` with other than one argument is `None`.
  The test `dependency_targets_hold_on_wasm32_as_cargo_decides` covers the forms listed above,
  plus two malformed inputs.
- **Why the pruning is needed.** `--filter-platform` alone keeps a native-only declaration when
  the same package is also declared for every target, as `euc_online`'s `euc_tls` with `client`
  is. The commit message says the first run found exactly this false positive. The test
  `a_declaration_only_native_targets_ask_for_is_left_out_on_wasm32` pins it.
- **The checks catch real cases.** `the_browser_builds_link_no_tls_and_no_async_runtime` runs on
  the real workspace:
  - with `https` on, the check fails and names all three `NO_WEB_TLS` packages;
  - the smoke fixture game passes `check_web_game`;
  - `euc_client` with its defaults is refused.
- **`ring` is not banned**, as the spec asks (TRAN-34's AEAD). The fixture covers it: `online`
  reaches `ring` and the build passes.
- **`check_web_game`** builds the game package with `"default"` on, the way `cargo build --bin`
  builds it. The existing `closure` already treats `default` as a feature key (server.rs:405 and
  :1261 on main).
- **`xtask web`'s refusal** comes before the build: `check_tls` is the first step of `run()`
  after the game is read. The message names `https`, `default-features = false` and the reason.
  Errors start with "web: ".

## Security

- **External commands.**
  - `rustc` runs from `$RUSTC`, or from `rustc` on the PATH. It runs through `Command` with
    arguments only and no shell, with `current_dir` set to the workspace or the game's manifest
    folder, so the toolchain file there picks the compiler.
  - `cargo metadata` runs with stdin null.
  - Nothing runs from untrusted input.
- **Game manifests.** `xtask web` already builds the game, so resolving the game's own manifest
  adds no trust boundary.
- No secrets, network access or unsafe code.

## Layers and licences

- No crate, dependency, layer edge or `deny.toml` change. `Cargo.lock` is untouched.
- `xtask` is not a protected path.
- The `webpki-root-certs` licence exception (wasm32 only) now rests on a check that enforces it
  instead of on the assumption that no web build ships. Ollie confirmed on 2026-12-01 that the
  exception stands (the entry's Still-open line).

## Tests

All six tests named in the spec exist on main under those names and pass in the base ci. The
fixture tests pin exact error text, including paths, so a change in how paths print would show.

## Findings

None blocking.

- **N1 (note).** The cfg set is `rustc --print cfg` without `RUSTFLAGS`. A browser build that
  adds target features (for example `+atomics` for threaded wasm) could resolve a
  `cfg(target_feature = …)` edge differently from what the check saw. No engine browser build
  uses such flags today: KERN-32's pool has no browser workers. If one is added, pass the same
  flags to `rustc --print cfg`.
- **N2 (note).** The builder ran it on Windows only and did not run the full ci there. Two
  `starter::tests` failed on Windows paths, which predates this commit; the opencode commit
  c204d906d6 "Fix main: starter tests name a local repository by a real file URL" addresses it,
  and that commit waits for its own retro-review. The full ci on Linux at 356e91b5 covers
  BUILD-31.
- **Provisional.** The builder marked it provisional on BUILD-30 and VER-31. Both are `done`.

## Result

Clear. The code meets the Done-when and the Review line. No filing.
