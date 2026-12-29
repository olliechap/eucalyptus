# TERR-45, trees and rocks in the navmesh: review

2026-12-29. From the Decision Maker, delegated by the project owner. Read: `d44792e5` and `d23cc5ef` on `nav-trees`,
with `reviews/terr45-ruling.md`, the build spec and its **Built**, the guide, and NAV-30's follow-up. Nothing of the
engine was built or run. One scratch program in `/tmp/char/m` runs a copy of `raster.rs` alone, for F4.

**Verdict: approved, with four small changes (S1 to S4).** The bake, the cache, the footprints and the tests are what
was asked for, and every figure in **Built** is inside its limit. S1 matters most: as the guide stands, a game that
follows it can take the wrong tree out. No second review is needed if they are done as written; a line for each is
enough. NAV-30's follow-up is right, and nothing of that review is open.

## The points

1. **Differences.** All accepted. The cut of a leaning trunk and the links in every touched column were agreed in
   `nav30-ruling.md`. Arrival within 6 m, and taking out whoever arrives, measures the way and not the packing. The
   carve test belongs in `src/raster.rs`. The control that shows nothing is a change that alters no tile: the test is
   not weak, and **Built** says why.
2. **Carving not timed alone.** Accepted. An obstacle that does not reach a tile costs an empty range of columns. A
   tile with trees has less floor to trace, which explains 21 to 27 ms against 39. The time of the whole tile is what
   a game pays.
3. **F4.** The check was right for a box that stands on the ground, but the sentence is too wide. See S3.
4. **The public field and the variant.** As ruled. Say both in the PR, with the line that a game adds
   (`obstacles: Vec::new()`).
5. **The guide.** The neighbours' lists are in it and the mapping of the outlines is right. It is not complete, and
   one thing in it is wrong. See S1 and S2.
6. **A tile that is covered whole.** Right. `TileCache::build` keeps its grid and gives no mesh tile, and taking the
   cover away brings the tile back (`a_covered_tile_comes_back`). If another obstacle that reaches it is added, moved
   or removed while it is covered, it comes back as a tile with no polygons, which is harmless. A level that is
   covered whole is `EmptyGeometry`, as in `bake_level`. Its automatic links do not come back; that is the known
   limit.

## Changes

**S1. The place in the list is not always the obstacle's place.** `gather` leaves out obstacles outside its bounds,
and puts those of earlier sources first. `baked_obstacle(i)` counts in `input.obstacles`, after that. The guide's list
has the neighbours' trees in it, so after one is left out each later `i` is another tree.

- The guide says: for a `TileCache`, `i` is the place in `input.obstacles`, not in `blocked`. Give the obstacles to
  the input directly, after `gather` of the ground (`input.obstacles = blocked`), and keep `print.index` and the cell
  beside each. The doc comment of `baked_obstacle` says the same in one sentence.
- Test in `tests/obstacles.rs`: a list whose first obstacle is outside the bounds and whose second is inside. After
  `gather`, `baked_obstacle(0)` is the second one, and removing it gives the bytes of the bake without obstacles. By
  hand, must fail: use the place in the list before `gather`.

**S2. The guide's code can be followed.** Found by reading:

- `ground` is not defined there, and further up the page that name is the `TerrainColliders`. Call it `floor` and show
  how it is made: a `HeightGrid` from `Terrain::nav_grid`, for the cell **and its neighbours**, since the bake reads
  `border_m` past the cell.
- `shapes` is the `FoliageColliders` that the page calls `trees`, and `with_foliage(trees)` has taken it. Say to clone
  it first, and use one name.
- One line each: `lists` come from `FoliageCellData::decode`; `cell_origin` and `key_base` come from the
  `NavCellLayout`; `tiles_per_side` is a pair, `(n, n)`.
- The line about `cache.baked_obstacle(i)` has 137 characters. Wrap it.

The block need not be compiled in this package. Put one comment above the matching lines in `foliage_nav.rs` that
names the guide's section, so that whoever changes one looks at the other.

**S3. F4's sentence, with a sunk box.** In my scratch run a box on the ground leaves no floor inside, as **Built**
says. One whose underside is 5 cm or more **below** the ground does:

| Side of the box | Underside at 0 | At −0.05, −0.1, −0.3 and −0.6 m |
|---|---:|---:|
| 1 m | 0 cells | 0 cells |
| 2 m | 0 | 49 |
| 3 m | 0 | 169 |
| 4 m | 0 | 361 |

Cells are walkable ones after erosion, 0.15 m a side. `min_region_area` is 8, so I expect them to stay in the mesh as
an island; the scratch run stops before that step. On the ground, the underside and the ground are one span, and it is
marked as solid above. Below the ground they are two, and the ground inside passes for floor under a high ceiling.
Rocks are sunk in the ground as a rule, so this is the usual case.

- Repeat your check with the underside 0.3 m down, and put both results in the sentence.
- If the island is there, file NAV-34 (below). It is older than TERR-45, and trees and rocks given as obstacles do not
  have it, so it does not hold this package up.

**S4. A tree under a deck does not wall off the deck.** `wall_off` pushes `(base, i32::MAX)`, so an obstacle under a
bridge or a storey also blocks automatic links on the floor above it. My ruling said "without an upper end"; that was
wrong for levels with storeys. The solid ends at the lowest solid of that column that begins at or above the
obstacle's top. Without one it has no end, as now.

- Test: a trunk under a deck that has a drop link at its edge, over the trunk. The deck's links are the same with the
  trunk and without it, and still no link crosses the trunk on the ground. By hand, must fail: `i32::MAX` always.

## Notes

- **N1.** NAV-30's follow-up measures whole ways in `cut_across`, and the 3.56 ms with paths of their own is, as far
  as the text shows, from before that. Run `bench_crowd_1000_own_paths` once more on this commit, in turn with the one
  before NAV-30, and add the figure. The limit stays 5 %. If it has been run since, say so.
- **N2.** Whether a low rock is stepped over goes by its foot. On a slope it can stand higher on the downhill side. A
  limit; one line in the module spec if there is room.

## For the build spec

Only if S3 finds the island.

```markdown
### NAV-34 No floor inside a solid

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | S | NAV-05 | todo |

**Why.** A closed solid whose underside is below the ground, baked as triangles, leaves walkable floor inside it when it
is wider than the erosion takes away. A path never gets there, but "the nearest point on the mesh" can.

**What.** Decide with a ruling between two ways: the space inside a closed solid is marked solid when `PhysicsSource`
gives its triangles, or islands that no start point reaches are left out of the bake.

**Tests.** A box of 1 to 4 m a side, 3 m high, with its underside at 0, −0.05, −0.3 and −0.6 m: no polygon inside. A
room with a door and a cellar with stairs keep their floors. No golden moves, or each one that does is named.

**Not in it.** Obstacles: they are cut out whatever the ground does.
```

## What next

S1 to S4 and N1, then `review` for TERR-45 and the PR after 1217. Then POP-33 and POP-24 as ruled in
`pop33-24-ruling.md`. NAV-33 comes before NAV-32. NAV-29 waits for a game with streamed cells that fells trees.

## Not checked

- No engine code was built or run. Tests, controls and figures are as reported.
- The table in S3 comes from a copy of the rasteriser with my own small maths types and flat ground, not from a whole
  bake.
- S4 and S1 are found by reading; I have not seen either happen.
- The PR's text is not written yet.
