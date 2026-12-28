# Review: PHYS-84 and TERR-03 on `saves-batch` (2026-12-28)

Decision Maker (delegated by the project owner). Read: `ff035565` and `05e1ac21`, against `reviews/terr03-ruling.md`
and `reviews/terr03-addendum-ruling.md`, with the pinned parry source. Nothing was built or run; the figures and test
results are the coordinator's.

**Ruling: PHYS-84 is accepted as it is. TERR-03 is accepted once one gap is closed: the path where a tile's job fails
has no test. No fault was found in the three places you asked about. Both may stay at `review`; TERR-03 may not be
marked `done` until PHYS-85 meets the activation row or a person accepts the miss.**

## Must change before the pull request

**1. Test a collider job that fails** (TERR-03). `staged_ready`'s error branch, `Batch::poll`'s error and the message
that names `physics.region_size_m` are new. The first is the only thing that stops a layer's tile from going live with
nothing to stand on. No test reaches any of them. In `euc_terrain/tests/layer_ground.rs`:
- `a_tile_whose_collider_cannot_be_made_does_not_go_live`, with 0 and 2 workers. Take the good `PhysicsWorld` out, as
  `a_tile_that_fails_to_load_leaves_no_batch` does, and put in one whose regions are not whole cells (300 m, say).
  - For layer A over a live tile: the error names `physics.region_size_m`. It comes from `on_loaded` with 0 workers and
    from `staged_ready` with 2. Nothing is staged. With the good world back, `on_layer_activate(A)` changes nothing,
    the ground is at 5 m, and the heap charge is the resident tile's.
  - For a whole cell: the same error, nothing staged, and a charge of 0 after `on_unloaded`.
- If physics accepts the tile on those regions because it lies inside one, choose a cell that crosses a border.

**2. Correct a comment** in `TerrainTileKind::unstage`: "No more than the staged tile's charge covered, so a refusal is
only a budget that has shrunk since". `HeapCharges::set` reserves the new charge before it gives the old one back, and
the resident tile can be the larger of the two (a hero tile under a plain one). So it can also be refused when other
cells have taken the room. What happens then, the old charge staying until the cell goes, is right. Only the reason
is wrong.

## What you asked me to look at

**Data layers in `payload.rs`: right.**
- `on_layer_activate` and `on_layer_unloaded` act only on their own layer's staged tile. `staged_ready` does not wait
  for another layer's, so its failure cannot fail this one.
- The tile and its batch cannot part. `stage` is last and replaces the batch of a tile that was replaced. Every way out
  (`unstage`, a refused `insert_tile`, `on_unloaded`) drops both.
- `on_deactivate` runs before `on_unloaded`, so there `unstage` finds no resident tile and the charge ends at 0.

**Triangle numbers in `query.rs`: right,** checked against parry 0.31.1.
- `triangle_id` is `col * rows + row` in cells, plus the number of cells for the second triangle.
  `shape_triangles` and `cell_materials` use the same order, and the triangles come out in parry's order as before.
- Every path that reports a material goes through `material_of`: exact rays and parry's (`exact_hit`, `ray_hit`), ball
  sweeps (`t.sub`), other sweeps (`field_triangle`), the mover (`stop.part`) and `triangles`. The remainder by the
  number of cells covers back faces too. `collider_info` gives the collider's own material, as it should.
- `field_triangle` runs only for a field with cell materials, and skips holes. `RayHit::feature` is unchanged.

**`Registry::tidy` inside `absorb`: it cannot drop anything in use.**
- An entry goes only when no strong reference to its shape is left. Such a shape cannot come back, and the entry's
  `Weak` keeps the address from being used again until then.
- At the moment of `absorb` the batch is borrowed, so all its shapes are alive: hulls, compounds and pieces. While it
  is in a world, the record holds the batch, so a later cut finds its hulls.
- A snapshot's shapes are held by the snapshot, which `take_detection_back` reads while it is alive.
- `by_content` keeps every hash that a kept entry names. A compound holds its hulls' forms itself, and a contact pair
  holds clones of its forms, so neither depends on the registry.
- `tidy` runs under the write lock, and regions of a grid share that lock.
- A batch that is refused halfway leaves entries that the next `tidy` past the limit removes.

## Notes, nothing to do now

- **PHYS-84 alone was not tested.** It passed clippy, and its tests passed with TERR-03 on top. That is enough if the
  two land together and are not reverted apart. Say so in the pull request.
- **`absorb` costs the tick one step per different shape,** not per part. A cell with thousands of different hulls would
  show it. The bench has two shapes besides the compounds, so it does not.
- **A layer's tile loaded over another's staged one replaces it for good.** If that newer one is then given up, the
  first layer goes live without its tile. This is TERR-02's "keeps the last one loaded", now safe but still a
  limit. Add a sentence to TERR-03's **Still open**.
- **`Ground::activate` takes the old collider out before it puts the new one in.** If physics refuses the new one, the
  new tile has no collider. The docs of `refused` say so. Accepted.
- **When `insert_tile` refuses a tile,** the heap charge stays at that tile's size though the old one is still
  resident. Older than this work, and small.
- **The parry fallback in `ray_hit`** is reached for a field only with exact rays switched off. Its material is right by
  reading, and has no test. Fine.
- **On a line between two quads:** `field_triangle` takes the lowest number on a tie, which rays need not do. A sweep
  and a ray that both land exactly on a line between two quads may name either quad.
- **The guide has no page on streamed ground.** `docs/guide/` never mentions `euc_terrain`, so nothing there is wrong.
  A short part in `big-maps.md` would help the first game that uses this. File it or add it, as you like.

## The figures

- `bench_cell_insert` 0.041 ms and destructible 0.124 ms: both within the 0.2 ms target, now with shapes the world has
  not seen.
- `bench_tile_activation` 0.49 to 0.59 ms: over the 0.3 ms limit. **Built**, the module spec and `progress.md` say
  "not met", with the machine, and the build spec has the `Person check:`. That is as ruled.
- The tick thread's 0.027 and 0.012 ms are printed and not recorded, as ruled.
- The gate's worst error of 0.34 mm against 1 cm, with a control at 2 cm, is sound: it measures the distance to the
  triangles from the tiles, not from the collider.

## Checked and in order

- PHYS-84: forms made in prepare and with the cuts; `absorb` before a late cut; `memory_bytes`; blocks of 16 KB; hole
  bits in the hash, which is all `field_form` reads; a new batch for each sample; every ruled test with its control.
- TERR-03: every ruled test is there, and the three layer tests. The feature is off by default. The docs of
  `with_colliders` state the cost without workers. `CookedShapeRef::triangle_materials` stays a mesh's only.
- PHYS-83, PHYS-85 and TERR-44 are filed. The scratch files are gone. The budget row, `verify/baselines`,
  `engine/layers.ron` and the goldens are untouched. Two commits, in the right order.

## Before merging

The checks for the whole workspace at the end of the batch: `cargo run -p xtask -- ci --affected --test-jobs 4` after
`git fetch origin main`. Also `cargo check -p euc_terrain` without features, and `cargo tree -p euc_terrain -e normal`,
which must not show `rapier3d`; I did not see either in your list. If PR 1206 lands first, rebase and run
`batch_forms` and `materials` again.
