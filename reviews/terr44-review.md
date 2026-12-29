# TERR-44 review: tree and rock colliders (2026-12-28)

Decision Maker (delegated by the project owner). Read: `0fdd6420..a5af5121` on `trees`. Nothing was built or run.

**Ruling: approved. No M. Four S, all small, and four N. Both figures are accepted as recorded misses, and PHYS-86 is
filed for them. All seven differences are approved. It may go into the PR when the S items are in and the wider checks
pass.**

## The two figures

**Accepted.** 3 ms and 1 ms in the ruling were my estimates, and so was the size of a cell: I said 600 to 1,500 solid
instances, and the dense forest has 79. Your cell of 1,500 is about 19 times that. The forest is inside every limit.

But they are not only my numbers. The world-partition spec has rows for the same work, for all cells of a tick together:
decode jobs at most 4 ms of worker time, and activation on the main thread at most 1.0 ms. Your second cell passes both
(4.32 and 1.51 ms). So write them down against those rows, not only against the ruling. The reference machine has
measured neither.

**The activation has a ceiling.** This is from reading `take_batch_parts`, and from your figures; I did not measure it.
It builds each *piece* it touches once, however many parts go from it, and a piece has about 64 parts. 1,500 parts are
about 24 pieces. One cut costs 0.054 ms more than without colliders, and 24 of them are 1.3 ms; you measured 1.38 for
99. So 99 trees spread over the cell already touch every piece, and 500 would cost about the same. What counts is the
size of the cell.

**Not in this package:** no slicing over ticks. A felled tree would then be solid for a few ticks. No batch made without
the felled ones either (D4).

File this in the physics build spec:

```markdown
### PHYS-86 Parts that are gone before a batch goes in

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | PHYS-56, TERR-44 | todo |

**Scope.** Outline, filed by `reviews/terr44-review.md`; expand before starting. A cell of 1,500 trees and rocks with 99
of them felled takes 1.51 ms of the tick to go live, for a row of 1.0: the batch goes in whole, and every piece is built
again without what is gone. Let a prepared batch be told on the job which parts are gone, with the handles of the whole
batch, so that the insert puts the right pieces in. To settle: how a payload kind learns of a cell's recorded removals
while it stages, since they are in the cell's delta until its entities spawn. Second, preparing and `destructible` for
the same cell take 4.0 ms on a worker: see what of it is done twice. Not before a game has such a cell, or the reference
machine is over a row.
```

## Findings

**S1. The cost of a hull is in its sizes, and your thick cell hides it.** Its rocks have 16 sizes; the forest cell has 34.
Two equations from your two jobs: about 0.05 ms for each size of hull and 0.002 ms for each part. A type with
`scale_range` 0.4 to 2.0 has about 75 scale codes, so its hulls alone take near 4 ms, however few parts share them. In a
browser that is on the tick.
- Add a third cell to the measurement, the thick one with at least 70 sizes of rock, and put it in **Built**. No limit;
  no speeding up here.
- One line in the guide: each size of a hull costs a cell about that much, so give small rocks a `Ball`.
- The comment on `thick` says "600 rocks in 40 sizes". It is 16: the rocks only get the codes where `n % 5` is 3 or 4.

**S2. `take_out` counts a refusal when nothing was removed.** After a tool puts a list in, each `apply_foliage_removals`
that finds nothing new still warns and adds 1. Return first when `indices` is empty. Add it to the test of the tool's
list: a second call leaves `refused()` at 1.

**S3. The guide loses felled trees for other players.** It says to send `FoliageRemoved` and call `remove_foliage` with
it there. When the cell is not loaded there, that gives `NotFound` and records nothing, so the tree stands when the cell
comes. TERR-10 is like that, and this package does not change it, but the page must say so: keep the event and apply it
once the cell is active, or bring the removals with the cell's delta. Say too that `remove_foliage` sends the event
again on the receiving side, so do not pass that one on.

**S4. Put the two misses beside the world rows** in **Built**, as above, with "PHYS-86". In the module spec, "costs the
thread that ticks 0.06 ms to bring in" needs "and up to 1.5 ms when trees all over it were felled".

**N1.** The axe snippet in the guide mixes `?` on `Option` and on `Result`, so it does not compile as one function. The
doc test on `StreamedFoliage` does. `.ok()?` on the last line makes them the same.

**N2.** `measure_foliage_colliders` gets the job's time as a difference between a run with no workers and one with two.
That is good enough for these figures. It includes no waiting for a worker.

**N3.** The box test at 20 m/s used a trunk of 0.3 m radius. My text asked about 0.2 m. The default
continuous detection stopped it, so this is fine; keep the radius in the sentence.

**N4.** A list that a tool puts in leaves the old trees solid where they were. You wrote it down, and it is right to
refuse rather than fell the wrong tree. If a live editor ever needs it, `stage` and `activate` can be called again for
the cell.

## The seven differences

| | Ruling |
|---|---|
| 1. `ConvexHull` exported by `euc_terrain` | Approved. It is in the signature of `FoliageShape::Hull` |
| 2. A batch physics cannot prepare: the cell goes live without it | Approved. Trees are not ground, and nobody falls through the world. It is logged and counted. A missing `PhysicsWorld` still fails the cell, which is right: that is the game's set-up |
| 3. One pass, one generation for a cell's removals | Approved, and better than my text. Readers only compare a generation, so fewer steps change nothing for them |
| 4. A tool's list takes no part out | Approved, with S2 |
| 5. One log line per type and scale, all counted | Approved |
| 6. A sleeping crate for the leaning ball | Approved. It is the harder case |
| 7. Sizes that a scale makes 0 or infinite are refused | Approved |

## What I looked for

- **The first commit only moves code.** Yes. The job keeps its name, the slot and the freeing are the same, and "last,
  so that nothing after it fails" still holds.
- **The tick thread does nothing that grows with the parts but the scan and the copy.** Yes at load. At activation the
  insert grows with the pieces (0.043 ms at 1,500), and the cut as above.
- **No path marks an instance removed and leaves its part.** Both functions go through one `mark_removed`, which takes
  the parts out from the very indices it marked. What is left is `FoliageInstances::mark_removed`, called directly, and
  a tool's list; both are written down.
- **Order at activation.** The list, then the whole batch, then the removals, in one call.
  `who_joins_late_has_the_same_handles` also compares the whole state hash, which is more than I asked for.
- **Data layers.** The kind does what the tile kind does. The case that worried me, B ready and A loaded over it, has a
  test, and so has a layer with nothing solid.
- **The default build names no physics.** All of it is behind the feature. The change to `on_layer_activate` is not: a
  layer that is given up no longer goes live with another's list, with or without physics. That is a repair.
- **Controls.** The seven by hand cover the ones I asked for but one: "leave out the turn" and "leave out the scale" for
  the trunk are there, and the hull's turn is a control in the test itself. Good.

# What I did not check

- Nothing ran. I took the figures and the controls by hand from **Built** and your message.
- The 0.05 ms for a size of hull and the ceiling of the cut are sums from your figures. S1's third cell tests the first.
- I did not look at the results of the wider checks, which were still running.
