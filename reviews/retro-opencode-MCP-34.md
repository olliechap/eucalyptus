# Retro-review: MCP-34 (opencode commit 1744ce626)

Reviewer: senior reviewer for the Decision Maker, 2026-12-08. Verdict and edits:
`reviews/done-sweep/opencode-ruling.md` row 4.

## Scope

- **Commit.** 1744ce626 "MCP-34 The 2D starter's web check". It was a direct commit to main
  ("Harness: opencode") with no PR and no review at merge. It is listed in
  `reviews/direct-commits.ron` (entry at :107 to :112, `review: None`).
- **Files.**
  - `engine/xtask/src/starter.rs` (+232)
  - `engine/xtask/src/web.rs` (+55/-)
  - `docs/starters.md`
  - the engine-mcp build spec and module spec, and `progress.md`
- **Read at.** origin/main 6964c53d. The `engine/` tree is ca9c0e04 there, the same as at
  356e91b5. `starter.rs` is unchanged since the commit. `web.rs` changed later in reviewed
  commits; its `cargo_command` and `Args::cargo_env` are unchanged.
- **Base ci.** The full ci at 356e91b5 ("ci ok", no skips).
- **Spec.** `build/ai-tooling/engine-mcp.md`:1425. Done when:
  - `cargo test -p xtask starter` and `cargo test -p xtask web`;
  - `cargo clippy -p xtask --all-targets -- -D warnings`;
  - `cargo run -p xtask -- starter-check 2d_top_down --web`, **logged**, ending
    `starter-check 2d_top_down: ok`;
  - `check-plan`;
  - `cargo run -p xtask -- ci`.

## Done-when

| Item | Evidence | Met |
|---|---|---|
| `cargo test -p xtask starter` and `web` | Base ci L16622 to L16691, all `starter::tests` (the four new ones at L16627, L16630, L16632 and L16633), plus `a_starter_is_prepared_from_a_local_repository` (L16643) and `a_starter_that_cannot_be_fetched_fails_or_is_skipped` (L16691), which failed only on the builder's Windows machine; `web::tests::every_cargo_command_takes_the_callers_variables` at L16654 | yes |
| clippy `xtask` `--all-targets` | ci "clippy" step | yes |
| `starter-check 2d_top_down --web`, logged | **No log.** The Built paragraph describes one run on Windows, which ended `ok`, but no log of it is on the project mount: a search of every file under `ci-logs/` for "starter-check 2d_top_down" found none. ci does not run this command, and the nightly entry has no `--web`. It could not be run here: 1.8 GB of disk is free, it needs a cold release wasm32 build (about 18 min, a 9 MB `.wasm`), and it fetches the starter repository | **no** |
| `check-plan` | ci "build plan check" (L23393) | yes |
| `xtask ci` | Base ci, "ci ok" | yes |

## Correctness

- **The engine's browser behaviour is unchanged**, as the Review line asks:
  - no engine crate is touched;
  - a page without its package still fails, as IO-16 requires;
  - the check works around the empty `content/` by cooking it, as a game would.
- **`xtask web` itself is unchanged in behaviour.** `cargo_command(&[])` gives what the three
  old `Command::new(cargo)` calls gave: `$CARGO` or `cargo`, with stdin null. The test asserts
  that the environment is empty when no variables are passed. BUILD-31's `check_tls` still runs
  before the build.
- **No prompts, and the check's target folder.** `step_env` holds `CARGO_TARGET_DIR`,
  `GIT_TERMINAL_PROMPT=0` and `GCM_INTERACTIVE=never`, the same variables the old
  `cargo_command` set inline. The cargo steps, the cook and the web build all share them, and
  tests pin this for the cook and the web build.
- **The cook** is the working tree's `eucalyptus-cook cook --project <check> --target pc-client
  --release`, run in the engine workspace. The check then requires
  `.eucalyptus/cooked/pc-client/content.mpak` and fails with a clear message without it.
- **`template_config`** saves only settings the catalogue marks `live`, through
  `euc_knowledge`/`euc_reflect` `save_value`. That merges into any existing
  `config/<module>.ron` and leaves other values in place, as `games_create` does.
- **Effect on runs without `--web`.** The check folder now has the template's `config/`, which
  the Review line accepts. The two settings for `2d_top_down` (`snd.cook_opus`,
  `cook.color_images`) are cook settings and do not change the test, clippy, shot or lean steps.
- **Failing early.** With `--web`, `smoke_missing` runs before any step, so a machine without
  Chromium, wasm32, clang or `wasm-bindgen-cli` fails at once. Even with `--skip-offline`, the
  check then fails rather than skips, which step 3 states.

## Security

- **Commands** run through `Command` with arguments only and no shell. Paths are passed as
  arguments.
- **Trust.** The starter is a project repository that `starter-check` already fetches, builds
  and runs natively. Building it for wasm32 and loading the page in headless Chromium on
  loopback adds no new trust.
- **Credentials.** No secrets. The no-prompt variables stop a credential prompt.
- No unsafe code and no network access beyond the existing fetch.

## Layers and licences

- No `Cargo.toml` or `Cargo.lock` change; `xtask` already depends on `euc_knowledge`.
- No crate, `deny.toml` or layer change.
- `ci/nightly.ron` (protected) is not touched; step 6 leaves that to a person.

## Tests

- The six tests the spec names exist and pass on Linux in the base ci, along with the new
  assertion in `a_starter_is_prepared_from_a_local_repository`. That assertion was not run on
  the builder's machine; the base ci covers it.
- **N1 (note).** In `the_template_settings_go_into_the_check_folders_config`, the line asserting
  that `3d_fixed` writes nothing depends on `new-game.ron` giving that template no live
  settings. A future template setting would fail the test for a reason that has nothing to do
  with the code. A template made inside the test would be steadier.

## Findings

- **H1 (holds the marking).** The Done-when's logged real run is missing (see the table above).
  Nothing in the code suggests it would fail: the browser smoke runs in every ci on the fixture
  through the same `web::run` and `web::smoke`, and the builder reports the starter passing on
  Windows. The Done-when still asks for a log.
- **N1.** A test depends on data (above). Not filed.
- **N2 (note).** `web_args` sets `smoke: Some(dir/web-shot.png)`, and the `unwrap_or` fallback
  in `run` can never be used. It does no harm.

## Result

The code is clear: correct and safe, with no layer or licence issue. The WP **holds** until a
logged run of `cargo run -p xtask -- starter-check 2d_top_down --web` at main ends
`starter-check 2d_top_down: ok`.
