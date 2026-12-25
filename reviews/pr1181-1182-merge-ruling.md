# PRs 1181 and 1182: code pin row and merge check

Decision Maker (delegated), 2026-12-25. This is the Decision Maker's ruling, not the owner's. Read at `e73f2647e`; nothing was built or run by the ruling.

**1. Code pin row: approved.** `engine/ci/code-pins/allow.ron` gains one row, `QueryTree::refill` in `euc_physics/src/query.rs`, class `call-only`, reason "called once during the call; nothing kept". The function calls its closure once and stores it nowhere; its three callers, all in `RegionParts::with_merged`, were read. `pending_max` stays 201. No other change under `engine/ci` is approved. The check does not see the thread-local `SEAM`; it was read by hand and holds no shape between moves. Teaching the check to read `thread_local!` is to be filed and does not block.

**2. Merge check: accepted at two commits, for this change only.** 47 of the 65 steps, every main test among them, passed at `e73f2647e`. The new commit may differ from it only by the row above and this file. Only xtask reads `allow.ron`, and nothing compiles it in. These must pass at the new commit: lockfile; the main test step narrowed to all of `xtask`; layer check; and every step from "code pin check" to "cargo vet". The other 44 steps stand on their pass at `e73f2647e`, because nothing they read has changed. This departs from the letter of "the exact merged tree" in `veh16-ruling.md` and `veh17-ruling.md`, and meets those conditions for this merge. It is not a precedent for a change to code, a manifest, the lock, a test, or any other file in `engine/ci`.

Conditions:
- The run is on a clean tree, with the same environment as the five parts, no `--allow-missing` and nothing skipped.
- `git diff e73f2647e` shows only the row and this file.
- `origin/main` is still `1cc1f0d1f` at the merge. If it has moved, this ruling lapses.
- PR 1181 merges only when PR 1182 is ready to follow at once, with nothing between them. Afterwards the tree of `main` equals the tree of the checked commit.
- If a step fails, nothing merges and nothing is `done`. A fix that changes anything else comes back to the Decision Maker.
- Both pull requests record the two commits, the last line of each part and this exception. The logs and the coverage proof are kept in the project's files.
- The next daily full check on `main` covers this merge. What it finds broken is fixed or reverted within the day.

**3. Record.** This file goes in the same commit as the row. The results go in comments on the pull requests, so the checked tree does not change.
