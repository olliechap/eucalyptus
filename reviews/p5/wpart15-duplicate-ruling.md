# WPART-15 built twice: which goes forward (Decision Maker, delegated, 2026-12-18)

**Ruling: PR #1114 (`claude/wpart-15`, ruling `reviews/wpart15-ruling.md`) goes forward. Stream A
drops cfc36379 from its stack. #1114 stays open, and nobody asks its thread to close it.**

## The two builds

| | Stream A, cfc36379 (local/anim-11, batch 2) | PR #1114 (one commit bd97182d on main b737a86d) |
|---|---|---|
| Model | A room is a `CellId` at reserved level 15; `GridDesc::MAX_LEVELS` 16 → 15 | Its own `InteriorId` space, with a host cell computed by the cook; `CellId` unchanged |
| Spec's 40 m load / 15 m activate | Load and activate together; 15 m cut to "WPART-39" | Built: `Loaded` within 40 m, `Active` within 15 m or on an open path; new live setting |
| Manifest | v2 only with interiors; v1 still written byte for byte | v2 for every world (72-byte header); v1 refused, so worlds are cooked again |
| Gate | `interior_hop` built (16 doors) | Split out as WPART-39 (filed, not built) |
| Where it stands | Unpushed. It waits for batch 1 to merge, then goes in a 6-WP batch PR | Visible, `mergeable_state: clean`, WP at `review`; full `xtask ci` not yet run |

The two rulings contradict each other. #1114's ruling has a Must-not: "use slab bits or a level
value for interiors". Both rulings filed WPART-39, 40 and 41, and they mean different things by
WPART-39. Only one can be merged.

## Why #1114

1. **Closer to merging, and the only one reviewers can see.** It is one commit against today's main,
   with no stack under it. Ours could not reach a reviewer until batch 1 merges, and it would then
   arrive as a second, conflicting WPART-15 inside a six-WP batch.
2. **Better fit to the spec.** It builds the spec's "activate when the portal is within 15 m or
   visible", which ours cut. It keeps `CellId` and `GridDesc` as they are, with no reserved level
   and no smaller grid maximum. Interiors attach to their exterior host as a diff. Ours needed
   guards in HLOD, debug, the cook surface, static frames and baked lighting, because rooms pass
   as cells there. Ours keeps two advantages: v1 still loads, and the gate is built. Neither
   outweighs the spec fit. Cooks are derived output, and the gate is a separately filed M.
3. **One review, not two.** Reviewing both would double the cost of the hardest part of the review,
   the person check of the MWMF v2 format, only to throw one away.

## What stream A does

- When restacking batch 2, drop cfc36379 entirely, along with its `reviews/p5/wpart15-ruling.md`,
  its WPART-39/40/41 and NAV-24 outlines, and its guide, audio and progress text.
- In 87a44446, drop the `fn walk_rooms` row from `engine/ci/code-pins/allow.ron`. Keep the NARR-09
  row, and retitle the commit "Classify NARR-09's code-pin holder".
- **Keep one piece, which does not depend on the design:** CHAR-23's metadata row
  `| P5 | M | CHAR-16, MAT-08 | todo |` in `docs/game-engine/build/rendering/character-rendering.md`.
  CHAR-23 is blocked until MAT-08 gives materials texture slots (`MaterialParams` holds factors
  only). Put it in a one-line docs commit in cfc36379's place that cites this ruling.
- When later commits conflict in `progress.md`, `docs/what-to-use.md` and `character-rendering.md`,
  take each commit's own text minus the WPART-15 text. No later commit touches `euc_world`. Run
  full `xtask ci` on the restacked batch 2 head before pushing (batching ruling, condition 5).
  Batch 2 is then five WPs.
- Keep cfc36379 under a local archive ref such as `archive/wpart15-rooms`, not pushed. WPART-39's
  implementer may mine its `interior_hop` fixture and route for ideas, but must build on #1114's API.
- Batches 1 to 4 do not wait on #1114 and #1114 does not wait on them, because they touch different
  files.

## For #1114 (through the coordinator, not on GitHub)

Run full `xtask ci` before merging. The person check of the MWMF v2 tables still stands. WPART-15
is marked done only when WPART-39 is at review, as its D9 says. When interiors reach the cook
(WPART-41), add the `docs/guide/places.md` section for them.

## Message stream A sends the coordinator

"WPART-15 was built twice: stream A's cfc36379 (rooms as level-15 cells, unpushed in batch 2) and
PR #1114. The Decision Maker ruled that #1114 goes forward
(reviews/p5/wpart15-duplicate-ruling.md). Stream A is dropping cfc36379 and the `walk_rooms`
allow.ron row when it restacks, and keeps only CHAR-23's dependency on MAT-08 as a one-line docs
commit. Batch 2 becomes five WPs. Please tell #1114's thread to carry on, to run full `xtask ci`
before merging, and that its WPART-39/40/41 numbering stands. Stream A will not take WPART-39
unless it is assigned."
