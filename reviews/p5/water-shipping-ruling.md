# How the water stream and CHAR-11 ship: ruling (2026-12-23)

Decision Maker (delegated by the project owner). Terms 1 to 9 of `rendering-batch-ruling.md` apply to each pull request below, unless changed here.

**Ruling: two water pull requests, one after the other: the lake, then the rivers. CHAR-11 goes in neither unless `main` is ready for it.**

| Pull request | Commits, in order | Opens |
|---|---|---|
| **A. Lake** | rulings and outlines; VFX-29; ENV-36; ENV-37; ENV-38; web storage targets | as soon as PR 1146 has merged and ENV-38 is reviewed |
| **B. Rivers** | rulings, if any; GEOM-33; ENV-39; ENV-08; CHAR-11 if ready; web storage targets | when A has merged and ENV-08 is reviewed |

## Why
- **One water PR loses.** It would hold seven packages, past the limit of six, and the lake would wait for ENV-39 and ENV-08, an M and an L.
  Splitting costs one more full gate. More than two would cost more, as one branch means one pull request at a time.
- **GEOM-33 is in B.** The lake does not need it, since `euc_client` adds no culling. It changes `euc_renderer`, so its tests reach
  almost every rendering crate, while A's packages have a few dependents. A keeps the documented limit until B lands.

## Order of work
1. **PR 1146 stays frozen.** Push nothing to its branch. It should merge next, because the lake waits on it. Water commits stay local
   until then, with a git bundle kept outside the container after each package, so a lost container loses nothing.
2. **When it merges**, restart the branch from `main` and replay only the water commits: `git rebase --onto origin/main 4171456cd`.
   Then run A's checks on that head, open A and freeze it. Work on B continues locally on top of A.
3. **When A merges**, do the same for B. If ENV-08 is more than a day later than the rest, GEOM-33 and ENV-39 go without it.
4. **The lake can be seen before A merges**: show ENV-38's two pictures as soon as they exist, marked as not merged.

## CHAR-11
It waits until PRs 1140, 1144 and 1149 (cloth simulation) have all merged. Its author then replays its one commit on `main`, resolves
`euc_char_render/src/feature.rs` by hand against the crowd code, and reruns the tests of `euc_char_render`, `euc_geometry` and their users.
A reviewer reads that file again. It is the last package in B, so it can be dropped alone. If the three have not merged when B freezes, it
goes by itself after B. It never delays A or B.

## Checks the author runs on the final head, before handing over
- `cargo fmt --all --check`; clippy over the workspace, all targets, `-D warnings`; `cargo check` of the changed crates at every commit.
- With `EUC_REQUIRE_GPU=1`, all tests of the changed crates and of their users, dev-dependencies included, from the one target the web storage
  step builds (below). Also `euc_env_render`'s with `EUC_RHI_WEB_PROFILE=1`, and `cargo check` of the client for wasm32.
- `check-plan`, `check-settings`, `check-deps`, `check-server`, `check-code-pins`, `check-provenance`, `budgets-sync --check`; cargo-deny if `Cargo.lock` changed.
- A review of each package by someone who did not write it, and the sign-off file for its pictures and approvals.

The full `xtask ci` is the merging thread's, once, on the tree that lands. If `main` has a new merge rule by then, that rule applies.

## Web storage targets
Once per pull request, as its last commit, by `web-storage --update` after the replay on `main`. **It builds the whole workspace's tests**, so
delete the other targets first and do that build once. Without 50 GB free, run the tests a few crates at a time instead, and the merging thread
runs `--update` and commits it before its gate. In a conflict take `main`'s file and rerun the tool; never merge it by hand. A may add only
`env.water`; B what ENV-39 and ENV-08 bring. Anything else, or a pair over 8 storage buffers, needs a ruling.

## The pull request body lists
Each package with what it built, its measured gates and its limits; "merge commit or rebase, never squash"; the head commit, every check run on it, and that
the full gate has not run; every new or re-blessed picture and its approval (`ocean_shore.png` is A's one re-bless); public API changes and what
they break (B: `InsertionPoint::PostGeometry`); web storage pairs added; Person checks open or carried; open pull requests that touch the same files.
