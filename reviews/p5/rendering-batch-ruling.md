# One pull request for the P5 rendering group: ruling (2026-12-23)

Decision Maker (delegated by the project owner). The question: may this group's packages share one
branch and pull request, with the full `xtask ci` run once by the thread that merges?

**Ruling: yes, for this group only, on the terms below.**

## Findings that shape the ruling

- The rule is one WP, one PR, `xtask ci` from a clean target, squash-merge (`docs/agents.md`, "Several
  agents at once"). The README asks that ci pass on the reviewer's machine, not only the implementer's.
- Two rulings already made exceptions. Stream A may put up to six WPs in one PR, a commit each, never
  squashed, with one full ci on the head. `reviews/p4-followups-ruling.md` item 6 did the same for four
  WPs, and says a WP that is sent back is dropped rather than holding the others.
- `reviews/mem23-ruling.md` section 6 let the merging thread run the full `xtask ci`.
- A full run is about an hour on four cores by `CONTRIBUTING.md`, and was reported at over two here with
  other builds running. Run for each package and again by the merger, it is several runs one after another
  on a shared machine, most of them on trees that never land.
- The purpose of the rule is that the tree that lands was fully tested, and that each package can be
  reviewed and reverted alone. Both survive batching if the terms are kept.

## Terms

1. **Size and shape.** At most six WPs. One commit per WP, titled `<ID> <title>`, holding its code, tests,
   docs and status change. One further commit, first in the branch, for the rulings and new outlines.
   Every commit builds. Order commits so that a dependency comes before its dependent.
2. **Merge.** A merge commit or a rebase merge. **Never squash**: squashing loses the review and revert
   units, which is what makes the batch acceptable.
3. **Review.** The PR has a section for each WP with what was built, its evidence and its Person checks.
   Each WP is reviewed and marked on its own. Merging the PR marks nothing `done`; a person does.
4. **Before handing over**, this thread runs on the branch's final head and records in the PR:
   - `cargo fmt --all --check`, and clippy over the workspace with `-D warnings`;
   - all tests of every changed crate and of the crates that depend on it (`xtask ci --affected` against
     `main` is the way to choose them);
   - the plan, settings, layer, server, budgets, code pin and provenance checks, and cargo-deny if
     `Cargo.lock` changed.
5. **The full gate.** The merging thread runs the full `cargo run -p xtask -- ci`, from a clean target,
   on **the exact tree that will land**: the head already merged with current `main`. It records the
   commit and the result in the PR. No green full run, no merge. `--affected`, `--resume` over an
   edited tree, or a run on an earlier head does not count.
6. **Honest wording.** Until then, the PR and each Built paragraph say the full gate has not run, and
   name what did run. "Tests pass" is not written for tests nobody ran.
7. **Freeze.** Once handed over, the head does not move except to fix that run. Later packages go in the
   next batch. If `main` moves in a way that touches these crates, the gate runs again.
8. **Failure.** Find the package at fault. Fix it in its own commit, or drop it and let the rest go; do not
   hold the batch for it. Either way the head is new and the full gate runs again.
9. **Joint gating.** The merging thread may gate several PRs in one run only on the combined tree it then
   lands. If it lands anything else, the run does not count.

## This batch

| WP | In the batch | Why |
|---|---|---|
| WPART-42 | yes, if not already merged alone | built and pushed |
| WPART-41 | yes | ready: `reviews/p5/wpart41-ruling.md` |
| VFX-17 | yes | ready: `reviews/p5/vfx17-ruling.md` |
| CHAR-11 | no | waits for PHYS-12; only its docs edit goes in, with the rulings |
| ENV-07, ENV-09 | only if their own ruling says ready | ruled on separately |

- **WPART-42's eight re-blessed goldens** are on a protected path. The batch does not merge until a
  person's approval of them is recorded. Batching does not weaken that, and a green gate does not
  replace it. If the approval is slow, drop WPART-42 to its own PR so the others can land.
- **PR 1138** touches the forward-light WGSL and the pinned particle module hashes. Merge `main` in after
  it lands and before the final head. VFX-17 takes its hashes and edits none.
- **WPART-41 and WPART-42** both edit the world-partition docs and `progress.md`. Put 42 first and resolve
  once.
- **Do not wait to fill the batch.** Two ready packages are a batch. A finished package does not wait more
  than a day for an unfinished one.

## Text for `docs/agents.md`

None now. This is a third exception of the same shape, and a general rule is a person's to make. If one is
wanted, the terms above are the draft.

## Scope and end

For this group's P5 rendering packages while it has one branch it can push. It gives no other thread
leave to batch, changes no Person check, protected area or approval, and does not let any agent merge
that could not merge before. It ends when the group's packages listed above have landed.

## Must not

Squash; merge on a partial gate; add a WP after the freeze; put a WP that is not ready in as a
placeholder; mark a WP `done`; describe an unrun gate as passed; mark an Open section Decided.
