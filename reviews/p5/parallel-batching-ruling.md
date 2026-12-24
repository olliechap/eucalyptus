# Phase 5 batching and first batch ruling (Decision Maker, delegated, 2026-12-23)

Read at `8e78c65`. The delegation names Opus 5.5; this ruling was made by `claude-opus-5-6`, because
the session could not start the named version. It read the repository and built nothing.

## Q1. Batching: yes

The stream A ruling covers stream A only, so this one stands alone. It holds while this session has
one pushable branch.

1. At most six WPs a PR, one commit each, titled `<ID> <title>`. Merge commit, never squash.
2. **The merge thread's full `xtask ci` is the only full run required.** The PR opens as "full gate
   not run" and cannot merge until the gate is green on its head. Record the SHA, result and skips.
3. Before opening, this session runs on the integrated head: fmt, and workspace clippy with
   `--all-targets`; tests for touched crates and their direct dependents; `determinism`,
   `budgets-sync --check`, and `check-lockfile`, `-deps`, `-server`, `-settings`, `-plan`,
   `-code-pins`, `-det-math`, `-feature-tests`; wasm clippy for browser code, and `cargo deny` if the
   lockfile changed.
4. Merge `main` before the gate. If `main` moves afterwards, follow `docs/agents.md`: merge, then
   rerun touched crates' tests and static checks.
5. Fixes are follow-up commits named for their WP. A fix, or dropping a WP, needs a new full gate.
6. At most three agents, each with its own worktree, target directory and crates, and
   `CARGO_BUILD_JOBS=2`. The session alone runs workspace-wide commands.
7. Integrate and push each WP as it finishes; unpushed work is lost with the container. Do not push
   batch 2 until batch 1 merges.
8. Expand each outline first. The PR cites this ruling and has a section per WP, including
   provisional dependencies. Status stops at `review`.
9. A change under a protected path (`verify/baselines`, `engine/layers.ron`, `engine/ci`, including
   `code-pins/allow.ron`) waits for a person.

## Q2. First batch

INPUT-21 then INPUT-22; TILE-16 then TILE-19; UI-35 then UI-36. All six are ready, provisional on
INPUT-11, TILE-05 or UI-11 (at `review`). None needs a person first. Settle these when expanding:

- **INPUT-22:** the setting is a toggle, but `set_copilot` takes a device. Turning it on makes the
  next unassigned pad pressed the copilot; turning it off clears it.
- **TILE-19:** `ResidencyManager` is keyed by `AssetId` and evicts by itself. Charge one pinned
  entry per map, with the id passed by the caller. `StreamedTileMap` stays the only evictor. Keep
  row-major order unless measured.
- **UI-35:** audits the open screen.
- **UI-36:** needs a new crate. **Approved:** `sys-locale` 0.3 (MIT OR Apache-2.0), only through
  `euc_platform`'s `window` feature, never in a server, recorded in AGENTS.md. Browsers use
  `web-sys`. Windows and macOS are person checks.

ADB-12 moves out: its new branch-switch budget row changes `verify/baselines`, so it could hold up
five other WPs.

## Second batch

ECS-43 (after stream A's GAME-16 merges), WPART-39, TILE-17, ADB-11 (without `tantivy`), WTHR-16,
BUILD-18. ADB-12 goes in its own PR, after ADB-11.

Not yet:

- Protected: MEM-22, MEM-27.
- Needs a ruling: UI-28, UI-31, UI-34, SCRIPT-07; IO-37 (trust keys); PKG-07 (clause sources).
- Needs a quiet machine: ADB-14.
- Needs devices: PLAT-40, PLAT-41.
- Split first: SET-07, after batch 1.
- Rendering or goldens: CHAR-11, ENV-07/09/24, VFX-17, UI-32, WPART-41/42.
- Later batches: IO-34, PLAT-42, TERR-39, TILE-18, UI-29, UI-30, WPART-40.
