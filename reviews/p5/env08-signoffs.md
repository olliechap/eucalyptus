# Lakes and pools: sign-offs for ENV-36, ENV-37 and ENV-38 (2026-12-23)

Decision Maker (delegated by the project owner). Judged at `4c38da260`, on the terms of `env08-ruling.md`. Every approval here is
delegated. Nothing here marks a package `done` or replaces the full gate.

**How.** The code and tests were read, and each picture was looked at enlarged, pixel for pixel. On lavapipe, `euc_env_render`'s 20 `water`
and 20 `ocean` tests were run and pass; the `ocean` build differs from this commit in one shader comment. No current build of
`euc_env_water`'s tests was at hand, so its moves were lifted out and run alone (ruling 2). The gate must run that crate's tests.

## Rulings
**1. ENV-36, `ocean_shore.png`: approved.**
- The line is gone. Mean green used to rise by 6.9 of 255 over three rows, 4.1 of it in one. It now rises by 5.7 over four, at most 1.6 a row.
  Nothing else in the far water moved.
- The rocks' feet are one to three rows shorter and bluer. That is right: their faces are now seen bent through the water too.
- ENV-38's search draws this scene at FLIP mean 0.0010 from the picture, of 0.01 allowed. No second re-bless is needed.

**2. ENV-37, `WaterQuery` for a body that moved: approved. D4's terms hold.**
- *Never moved, same bits.* A body without keys skips the new code. The test file lost only its import list; no old test was edited.
- *Moved.* The surface and the authored depth gain the rise, `flow_mps.y` gains its speed, and there is no water where a negative rise takes
  the authored depth to 0 or below. `has_water` and `bodies_in` reach the highest rise of every key kept.
- *Speed looks back* over the tick that ended. Accepted: looking ahead, a call at a tick would change what the tick before it answered.
- *A key is `{from_tick, from_m, to_tick, to_m}`, not (tick, rise).* Accepted, and it replaces the pair in D3. A pair cannot cut a running
  line without rounding it again, which changes ticks already read. D3 exists to prevent that, so the pair was the ruling's mistake.
- *Checked apart:* 3,000 random runs of calls ahead of, at and before one another, some from tick 2^54. No rise or speed before a call
  changed a bit, a world given the keys agreed at every tick, and with a call every tick the last 126 ticks read back.
- 126 ticks are 0.98 s at 128 Hz, against the 250 ms that netcode rewinds. Enough.

**3. ENV-38, `lake_day.png` and `lake_lamps.png`: both approved.**
- `lake_day`: sand to green to blue with depth, a soft shore, ripples that shrink with distance, and the sunk rock and its shadow in place.
  Three or four pale pixels right of the rock are wrong. They are the stated limit at a thing's outline.
- `lake_lamps`: three streaks, each under its lamp and in its colour, long and broken by the ripples. The far bank is lit but not mirrored,
  which is ENV-39's.
- Both draw at FLIP mean 0. They are 256 by 160, so they guard the look, not fine detail.

**4. ENV-38, `WaterWorld::still_surfaces` and `StillSurface`: approved.** Read only. The outline is shared, not copied. The level is the
query's at `alpha` 0, and a body is left out by the rule that makes a query dry. No type of the renderer enters `euc_env_water`.

**5. ENV-38, the new search for the bed, for the sea too: approved.** It goes past "change its look beyond D8", and that is waived for this
search only. The alternative is two searches, one known to draw ragged patches over an uneven bed. The sea keeps its look where it is
guarded: noon and sunset at FLIP mean 0, the shore at 0.0010, ENV-07's test functions unedited, ENV-36's gates within 3.1% of 10% allowed. Any
later change to the sea's look needs a ruling again. The search reads more texels, so VER-20 times the sea with it as well as the lake.

**6. ENV-38, the limits near the picture's lower edge: accepted as stated.**
- *Stretched up to three times.* The code bounds it at 1 / (1 - 0.67), and the test measures 21 rows for 7. Before, the last row smeared over
  62. In the larger views it reads as refraction, though a rock's side there is ragged.
- *9% of the pixels over 10% off,* in one view: the 200 m pond, straight out from 6 m up. That bed is nowhere in the picture, so no search in
  the picture can find it. The error grows from nothing and shows no line. This figure is the author's; no test holds it.
- The guide, the spec and ENV-38 all say so. How it looks while the camera turns is VER-23's to see. If it distracts there, open a package
  for it; do not loosen a gate.

**7. Web storage targets: approved in advance.** `engine/ci/web-storage-targets.ron` may change on the terms of
`rendering-batch-signoffs.md` 3, read against the file on the `main` this lands on:
- Written by `web-storage --update` on the combined code, never by hand, with every `tests` entry still there. Tests may be added.
- `env.water` is the only new pair, with at most 4 storage buffers in a stage. No pair goes: `env.ocean` and `env.ocean_copy` keep their
  layouts, so they keep their signatures.
- `exempt`, `exempt_crates`, `features`, `profile_absent` and `web-storage-allow.ron` are unchanged. Anything else comes back for a ruling.

**8. Carried.** All three on a real GPU, and a turning camera over a bed near the lower edge: VER-23. Shading time of lake and sea: VER-20.

## Second review of ENV-38: nothing blocks the merge
One fault, older than the first review's fixes, was found and fixed with ENV-38. An outline that touches itself at a corner, such as two
ponds that meet in one point, could be cut into a triangle outside the outline: water was drawn there and a query was dry. `clip_ears` now
refuses when its last triangle faces down, so `undrawn_water` names the body. Islands on cuts, as the guide describes them, were never
affected (18,000 tried).
