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

# Rivers pull request: sign-offs for GEOM-33, ENV-39 and ENV-08 (2026-12-23)
Decision Maker (delegated by the project owner). Judged at `8c4282385`, on the terms of `geom33-ruling.md` and `env08-ruling.md`. Each
picture was looked at enlarged, pixel for pixel, and the larger sheets at full size. Rivers' numbers were read
from runs on lavapipe; the 49% in 17, and those of GEOM-33 and ENV-39, are their authors', whose tests pass here.

## Rulings
**9. GEOM-33, culling conservativeness: approved.** The one change to the cull is the point where the next frame's pyramid is built. It
holds the opaque scene alone, so it only loses depth that hid drawable things. The ruling's gates hold: under a sea and a lake, both
pipelines, setting on and off, counts, albedo and ids are the dry run's; dry frames are the same bits. 5,339 pixels against the 3,900
worked out by hand is the ruling's arithmetic, as it allowed for. Rivers draw in `env.water` at `Lighting` and are covered.

**10. ENV-39, `lake_far_shore.png`: approved.** Trees, bank, rock and house stand in the water in their places, the lit windows as long
broken streaks, and the image softens toward its far end. About ten pale pixels by the lowest boughs of the trees on the right are sky
where the bank should be. Accepted as a limit; "none" in ENV-39's table is true of its test's scene, not of every one.

**11. ENV-39, the departures from the ruling: all accepted.**
- *No side fade.* The ruling's fade took the shore out of the water at the sides. Its reason, no hard edge, is met.
- *More halvings, borrowed light, eight spread places.* Each mends a fault that shows (slits of sky, a mirror behind near water that is
  not one). The cost is counted: 24 reads a pixel on average, 74 at most seen, 192 at most by the text. VER-20 times it. If `high` is over
  its budget there, these are cut first, and `high` stays the default until then.
- *The height rule.* Right for what lies level. It does not speak for a steep roof.
- *The hold on small bright things.* It also dims a window 1 m wide beyond about 120 m. A dim window is better than white pixels that
  jump, and the guide tells a game to give a lamp a light. VER-23 looks at a lit town across a lake at night; if it reads as dark, the
  hold gets a package of its own. It is not to be loosened to fit.
- *The pattern that changes only in a jittered view:* accepted. It has not been seen through post's own pass, which VER-23 does.

**12. ENV-39, the jetty's lost underside: accepted.** The picture never holds it. The water shows what is behind instead, and in the
sheet the jetty's image reads as one: its edge and posts are there. The guide says so.

**13. ENV-08, `river_bend.png`: approved.** The river reads as moving water: brown and clear at the edge, broken sky and bank in it, the
fir's shadow across it, no seam and no weave.

**14. ENV-08, `river_mouth.png`: refused as it is.** The strongest line in the picture runs straight across the mouth. It is not the
river's: with no river and one lake over all of it, the same line is there. It is the test's ground, whose bed lies 1.1 m deep behind a
bar 0.45 m under the water, and the far side of the bar is out of sight. But this picture is there to show that a mouth has no line, and
a real one would hide in it. What makes it good: let the bed come up before the shore. In `Country::ground` (`tests/rivers.rs`),
`deep` becomes `f64::from(a.depth_m) * (0.1 + 0.6 * open).clamp(0.0, 1.0)`, and its comment says so. That was drawn and looked at: the
river turns into the lake with no line. **The re-blessed picture is approved in advance** if that line is all that changes what it
draws, and `river_bend.png` is not re-blessed (it draws at FLIP mean 0.00002).

Done on these terms: the picture in the commit is pixel for pixel the one drawn and looked at for this ruling.

**15. ENV-08, `river_surfaces`, `RiverSurface`, `RiverSection`: approved.** Read only, and the ruling's text to the field. The sections are
the query's own, shared and not copied; a dry river is left out by the query's rule; no type of the renderer enters `euc_env_water`.

**16. ENV-08, the current in a bend: the gate's wording changes.** The query's current turns at once at a section; a drawn one with no
seam cannot, and differs by half the turn at the joint. The 5% forgot that. By a model of both bends, the drawn current is on average
0.5% and 0.7% off a smooth bend's and the query's 2.3% and 2.4%, so nothing is gained by bringing it closer. The gate is now: within half
the turn at the river's sharpest joint plus 1%, in bends at least twice as wide in radius as the river. Measured: 5.62% of 5.64%, and
3.47% of 4.36%. The test asks this already and is not to be loosened.

**17. ENV-08, the mouth's two gates: accepted.** The first is read as a difference in light, 13.6 nits of 15.2 allowed; as a share it would
be 1.50% against 0.60%, which is the turn from a dark river to a lake twice as bright. The line test is what finds an edge, and stays at
1.5%: 1.17% at most, where the fault it was made for read 49%. Neither may be dropped for the other.

**18. ENV-08, ripples: accepted.** Half run against the wind, over three octaves, at a twentieth of their pace in a quick river, with a
second set. D6 and D13 are changed by this for rivers only; lakes keep D6. A ripple seen moves as a float does within 5%, which is what D13
was for. From high up a far river still shows some regular glitter. VER-23 looks at it moving.

**19. Web storage targets for this pull request: approved in advance** on the terms of ruling 7, read against the file on the `main` this
lands on. GEOM-33, ENV-39 and ENV-08 add no pair of their own: rivers and every tier use `env.water` with the lakes' layout. So `env.water`
may be new only if that `main` does not have it, with one signature and at most 4 storage buffers in a stage. No pair goes, every
`tests` entry stays, and tests may be added. Anything else comes back for a ruling.

**20. Carried.** Water of all three kinds on a real GPU, and a phone at `low`: VER-23. Shading time of each tier, of rivers
and of a deep bed under water: VER-20.

## Second review: nothing in the code blocks the merge
The refused picture (14) does. Two minor faults: the water reads the scene's light unclamped, so where a device stores a light over 65,504
as infinite its image is not a number; and a river that the sea covers for more than two widths shows a line at the sea's edge.

**21. `river_bend.png` and `lake_far_shore.png` re-blessed after the move onto newer `main`: approved** (Decision Maker, delegated, 2026-12-23).
Judged from the old and new pictures, enlarged and pixel by pixel, the code and the reported runs; nothing was built or rendered.
- *Measured before this ruling.* FLIP mean 0.0118 and just over 0.01. With ENV-31's default off and the older sky read in the reflection put
  back, 0.00003 and 0. Either one alone put back still leaves 0.0099 to 0.0109, so both are the cause.
- *It fits what is seen.* The undersides of boughs, near black before, gain a little blue sky (about +3, +4, +9 of 255), as in ruling 10 of
  `rendering-batch-signoffs.md`. The firs' broad sides lose 1 to 3 of blue, and the house turns slightly warmer: light by direction (ENV-31).
- *What 10 and 13 guard has not moved.* River: clear brown edge, broken sky, the fir's shadow, no seam; its water is within 0.1 on average.
  Lake: trees, bank, rock, house and long window streaks in their places; the open sky is identical in the lake picture.
- *Conditions.* The bound stays 0.01. Only these two files change; `river_mouth.png` and every other golden keep their bytes. The files begin
  `aabe61a1` and `f1b4c3a6` in SHA-256. Other bytes or another cause is a new check. `lake_far_shore` is drawn in `tests/water.rs`, not
  `rivers.rs`, so all of `water.rs` must pass too, and the gate runs on the tree that lands.
- *Noticed.* Two single pixels of the river picture, one in the big fir and one in the water, gain 11 and 13; not explained, and harmless. The pale pixels by the right-hand trees (10) remain.
