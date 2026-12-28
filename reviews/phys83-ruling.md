# PHYS-83: contacts read the triangle's material

Decision Maker, 2026-12-28, delegated; not the owner's. It read the code and built and ran nothing. **Approved to build**, with these rules.

1. **A patch over several materials** has the mean of its points' materials, each weighted by what that point pushed: its impulse as carried from the last tick, not the tick's total. Where all points have the same value it is used as it is. Where nothing has pushed yet, points no more than 5 mm further off than the nearest count alike and the others not at all. The place of each point's part is kept for a contact that only turned.
2. **Rolling resistance** is worked out where the manifolds are gathered for the solver, so the snapshot's format does not change. A point whose two materials have none counts with `physics.rolling_resistance`; of two that have one, the greater.
3. **`CollisionEvent::Impact`** names for each side the material that took the most push in that tick over all the pair's points, the lowest id on a tie. The two change sides where a grid turns the pair's sides round. Pairs without materials are as before, and so are `ContactBegin` and `ContactEnd`.
4. **One lookup** from a part to its material serves both steps. There are three ways to number a field's parts: the engine's, two to a cell and row by row; the stored materials', column by column; and Rapier's, column by column with every second triangle after all the first. A wrong one gives a wrong material and no error, so the uneven field is tested first.
5. **Static batches and copies over a region's edge** find their materials too. A mark on the collider says that it has any.
6. **On Rapier's step** a manifold has the material of its part, since it has one friction and one restitution. Rolling resistance stays the engine's step's alone.

**Gates.** Without triangle materials every bit and golden is the same on both steps, and `bench_city_step` and `bench_seam_field_4k` take at most 0.2% more instructions. With a material changing from cell to cell, the field of 4,000 takes at most 3% more than on the same ground without, or it comes back. A golden may move only in a world with triangle materials, and each is named. No public type changes but in what `Impact`'s two fields say.

**Known limits**, in the module's spec: a body half on ice does not turn by itself; a patch keeps at most four points, so a small spot under a large body does not count; on Rapier's step a border is not smooth. A game that needs more gets a new package.

**Before `review`**: the physics and vehicles suites, optimised and debug, on both steps, and `xtask ci --affected`. It comes back if a gate is missed or a golden moves in a world without triangle materials.

**Tests asked for**: sliding on each material of a mesh and a field as on it alone; a field with more rows than columns, a hole and no symmetry; a box over a border; a bounce, a tilted box's corner and a roll by the part; `Impact`'s material, from four corners on two, with the sides in either order and on a grid; the same bits after a restore, awake and asleep; a static batch and a copy over an edge; and a mesh with materials on both sides. The last falls away, since a dynamic body refuses meshes and fields.

**Changed while building, by the implementer.** On Rapier's step with the engine's detection a manifold is named by its nearest point's part, not its first point's: a box that landed on its edge over one side of a border took the other side's bounce. A flat box's impact over a border is tested on the engine's step alone.

**Second reading (Decision Maker, 2026-12-28, delegated; not the owner's).** It read the code and ran nothing. The parts' values are kept with each patch, since looking them up every tick cost 13%. A body-state restore did not clear them, so a body put back on one material could go on with another's, and a sleeper struck in the first tick after a restore could stop the program. The tests had used full snapshots only, which copy everything. Required: the values are cleared with the patches, every pair that is solved has its own, and tests restore body-state snapshots into the world they came from.

On Rapier's step a flat body over a border has the material of one part: with the engine's detection the one under its nearest point, and with Rapier's own that of the first part in the merged contact. That is accepted there. With these in and the checks passed it may go to `review` without a third reading.

*What came of it:* both faults were seen in tests before the mend, the second as the panic that the reading foretold: `what_is_put_back_on_a_cell_has_that_cells_material_again` and `a_sleeper_put_back_and_struck_at_once_rolls_by_its_cells_material`, each with and without a region's edge between. The slide over a border is put back from body states too.

**What came of the gates**, in millions of instructions.

| | PHYS-82d | Now |
|---|---|---|
| City, 30 steps, no regions | 4,639 | 4,616 (-0.5%) |
| `bench_seam_field_4k` | 1,361.5 | 1,360.2 (-0.1%) |

| 4,000 boxes on terrain, each over the corner of four cells | One material | Four that take turns | |
|---|---|---|---|
| The same values, before the mend | 1,329 | 1,348 | +1.4% |
| Friction that differs by a hair, so each patch has a mean to work out | 1,328 | 1,360 | +2.4% |

The first way, which looked each part up every tick, took 13% more. The city's gain is that of two functions of the solver now always built into their callers, less what this costs. The city ends in the same state, to the bit, as before. No golden moved.
