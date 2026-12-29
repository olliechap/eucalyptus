# Review of PROC-32, parking lanes in generated streets (2026-12-29)

From the Decision Maker, delegated by the project owner. Read: `git show 9f094cb7` (source, tests, docs), the mends of
POP-25 in `e9821dec`, the drawing and its data. I built nothing and ran no test; the numbers of the runs are yours.
The rows of `progress.md` and the points of the drawing I compared with two small scripts.

**Verdict: the code, the tests and the guide are accepted as they are. One thing in `progress.md` must change (M1):
the rows you took out were not only an older copy, and facts went with them. After that it is accepted without another
review, and the WP stays at `review`.**

## Must be fixed

### M1. The removed rows of `progress.md` hold facts that the kept ones do not

Taking the second copy out is right: a table must not have two rows for a module. But both copies were changed after
they parted, so neither is the older one. Rows 8 and 13 lose nothing. The others lose this (statuses as the build
specs have them now):

| Row | Only in the removed copy | What the kept row says wrongly now |
|---|---|---|
| 9 IO | IO-39, `io.budget_world_mb` | |
| 10 Asset database | ADB-12, 15, 16, 17 and 18, as built and in review | ADB-12 is still to come in P5 |
| 11 World partition | WPART-40 (portal frusta), 47, 48, 49 and 50, as built and in review | WPART-40 is still to come in P5 |
| 12 Terrain | TERR-39 and TERR-43, the shelter masks, as built and in review | |
| 14a Tilemaps | TILE-18 and TILE-20, as built and in review | TILE-18 is still to come |
| 14 Weather | WTHR-17, as built and in review | TERR-39 is still to come in P5 |

Most of these stand further down in the file too, but the table is "the matrix of where every module stands".

*Mend*: put these phrases from `git show HEAD~1:progress.md`, lines 129 to 136, into the kept rows, and take ADB-12,
WPART-40, TILE-18 and TERR-39 out of what is still to come. Take each status from the WP's build spec, not from either
copy. *Check*: each WP number of the removed rows is in the kept row of the same module.

## Should be fixed

**S1. The drawing does not show the path of the body.** `TrafficFlow::pose` gives the place of the front and the way
the curve goes there, and the drawing hangs 4.2 m of car straight behind that. The vehicle has both axles on the path.
So in the drawing the tail goes 0.7 m over the outer edge of the parking lane as the car pulls out (4.87 and 4.90 m
from the middle of the car lane; the edge is at 4.15), and a corner goes 0.07 m over the middle of the road. With both
axles on the curve my model has the car of 4.5 m inside both edges, and one of 5.2 m some 0.1 m over them, on a
straight street; a bend of 250 m adds about 4 cm over the 9 m of the curve (estimates).

So I do not think that anything is wrong with the cars, but the sentence under **Built** says more than was seen.
*Mend*: draw the vehicle's own place and way (or the two axles on the road), or write only: "A car pulls in and out on
the outside and on the inside of a bend of 250 m (its front's path, drawn)". If the body drawn that way still goes
more than 0.2 m over the parking lane's outer edge, send it to me: people walk there.

**S2. "Every one is full"** under **Built**: the test lets a piece be three cars short, for the 5 m at each end. Write
"none is more than three cars short of its length".

## Against the ruling

- **The rules 1 to 7** are all in the code. The width is asked of the narrowest point, with 1 cm to spare; only roads
  with traffic are asked; a road that terrain refuses is `Invalid` only; the points keep their width.
- **Byte for byte**: the field is left out at 0, and the unit test shows it. No golden, version, layer, baseline or
  supply-chain file is in the commit. `Cargo.lock` has three edges more and no new crate.
- **Assertions**: none that was there changed. `lane_input` moved as it was. Making `node` public in `tests/common` is
  fine.
- **`cars_park_along_a_baked_road`** proves what it should. The bend test in it has its sides right (a bend to the
  left has the kerb outside), it asserts that there are such bends, and it looks at each spot by its own number on the
  road, so no car can count for another piece. 64 places to look from is a good answer to the reach of the list.
- **`a_car_pulls_in_on_a_baked_road`**: `at_kerb` counts only cars that stand at the kerb, and the second car is asked
  for on
  top of the first. Right.
- **The five controls** each fail a test. The 126 m without a car at 0 m agree with the model in the ruling.
- **Docs**: guide, module spec, PROC-20, PROC-27 and PROC-29 say what they should. The time of the tests is no matter.

## POP-25

I looked at the mends in the code. None is missing:
- **M1**: `Place::is_long` keeps the first spot, from 4.51 m on. That is what I asked for, with room for rounding.
- **M2**: both halves are there (`looks_for_kerb` with `open_m`, and a car on its way that gives its place up), and
  `somebody_stands_before_the_place` has the three cases.
- **S1**: `left_kerb`, and the test has all 30 phases. **S2**: `kerb_asked` and `kerb_waited_s` are in the hash.
  **S3**: done.
- **Limits**: all five are in the module spec, and what matters of them in the guide. The outline of POP-31 has the
  points of the review.

## Not checked

I ran nothing. I did not read the runs' logs beyond the controls' script, and did not check whether the two copies in
`progress.md` stand on main in other tables too. My figures for the body in a bend are estimates.
