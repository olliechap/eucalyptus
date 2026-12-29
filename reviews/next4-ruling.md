# The next package: TERR-44, tree and rock colliders (2026-12-28)

Decision Maker (delegated by the project owner). Read: `1e8fa2a4` on `next-pr`. Nothing was built or run.

**Ruling: build TERR-44 next, from the text below, size M. It is not on your list. Since TERR-03 a player stands on
streamed ground, but walks, drives and shoots straight through every tree and rock on it. The game gives each solid type
its shape when it registers the payload kinds; the cook and the world's files do not change. After it: POP-15, then
POP-17. No protected file, crate edge, setting, golden, code pin or new crate, and no change in `euc_physics`.**

## The choice

I weighed three things: does a player meet it in every game of that kind, does it start today, and can this machine test
it.

| Candidate | Depends on, on this head | Why not first |
|---|---|---|
| **TERR-44** tree and rock colliders | TERR-03 review, TERR-08 done, TERR-10 done | **First.** Every 3D game with grown terrain meets it in its first minute. All CPU, tested headless |
| **POP-15** lane changes | POP-13 review | **Second.** Cars stand at the end of a lane that leads nowhere, and nobody overtakes. POP-20 waits for it. Traffic has had five packages in a row, so it can wait one |
| **POP-17** parking | POP-13, POP-11, both review | **Third.** Streets without parked cars look empty |
| POP-14 cars near the player | BEH-12, todo, size L | Blocked. It is what traffic needs most, by way of BEH-12 |
| POP-18 spawns hidden by buildings | open | Cars already appear out of view; this only brings them nearer |
| POP-19 lights that answer | POP-16 review | Its own text wants `match_junctions` made incremental first |
| POP-21 which junctions have lights | open | A game can already switch lights off by hand. Changes the `.mlane` format and a golden |
| PHYS-83 contacts read the triangle's material | PHYS-02 done, TERR-03 review | Queries read it already. It only changes what slides |
| GAME-64 agent commands | GAME-17 review | Helps who builds, not who plays |
| NARR-10 phone messages | NARR-09 review | One kind of game |
| TERR-38 marks that stay | TERR-06 done | Renderer work, and there is no real GPU here to judge its cost |
| LGT-67, LGT-68, CHAR-50, CHAR-52 | open | P5 and P6, and judged by eye or on a GPU |

I do not pair TERR-44 with a second package. It touches two crates, and its guide page is new.

## What is there

| There | Where |
|---|---|
| Each cell's trees and rocks, sorted by type, with place, turn and scale. Servers load them | `MTFL`, `FoliageKind`, `FoliageInstances` |
| `CollisionClass` on a type. Nothing at run time reads it | `foliage_type.rs` |
| Removal by key, recorded and saved, applied again when the cell loads | `remove_foliage`, `apply_foliage_removals` |
| A batch prepared on a job and put in when the cell goes live | `collider.rs`, for the ground |
| Batches with capsules, balls and cooked hulls, up to 65,535 parts | `StaticBatchData`, `PreparedStaticBatch` |
| Taking parts out of a batch, many at once, with no debris | `replace_statics_with_compounds` with no children |
| A batch marked so that its first cut is as cheap as a later one | `destructible()` (PHYS-56, review) |
| The body and part of a batch, on every query hit | `RayHit::body`, `RayHit::part` |

| Not there | What follows |
|---|---|
| A shape for a type | D1 |
| A scale for a part of a batch | D3 |
| A way from a hit back to the tree | D5 |
| A guide page for streamed ground in 3D | It comes with this package |

## Decisions

**D1. The game gives the shape, when it registers the kinds.** Not `FoliageType`, not `MTFL`, not the terrain file.
`TypeFile` says it already: "how one is drawn and collides is the game's", and drawing works that way
(`FoliageTypeDraw`). It also means that a thicker trunk cooks nothing again: `FoliageType` is part of the cook's key.
`CollisionClass` stays what the author wants of a type, and `FoliageColliders::check` holds the shapes against it.

**D2. Three shapes: `Trunk`, `Ball` and `Hull`.** A trunk is a capsule on the instance's own up axis. Its round foot
goes under the ground, so that nothing catches on it and a slope shows no gap. A ball is a cheap rock. A hull is any
other rock, from a cooked `.mphys` or written out. No meshes, and no crowns.

**D3. Scale.** A trunk or ball is scaled in its numbers. A batch part has no scale, so a hull's points are multiplied
and written as a shape of their own, one for each type and scale code that the cell has. Scales have 256 codes, 2.2 %
apart, so instances share them.

**D4. The batch is always the whole cooked list, and what was removed is taken out after it goes in.** Not a batch
without the felled trees. A batch's handles come from its content; if it were made from what still stands, a player who
joins late would have other handles than one who saw the tree fall.

**D5. A hit names its tree.** `StreamedFoliage::instance_of(body, part)`. With `FoliageInstances::removal` and
`remove_foliage`, that is all a game needs for an axe.

**D6. Every batch is marked destructible.** Any tree can be removed, so no switch for it that peers could set
differently. It costs a fixed body for about every 64 parts.

**D7. `Soft` gets nothing.** Slowing what goes through a bush is not a collider.

**D8. No new parameter on `register_payload_kinds_with_colliders`.** It is on `main`, and games may call it. The foliage
goes in through `TerrainColliders::with_foliage`.

---

# Replacement text for the build spec

Replace the TERR-44 entry in `docs/game-engine/build/world/terrain-foliage.md` with:

### TERR-44 Tree and rock colliders

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P4 | M | TERR-03, TERR-08, TERR-10 | todo |

**Goal.** Trees and rocks are solid. While a cell is active, each of its instances whose type has a shape is in the
session's `PhysicsWorld`, where it is drawn, at its scale and turn. A hit says which tree it met. A felled tree is out
of the way in the tick it is removed, and stays out when its cell or a save loads again.

**Read first.** `reviews/next4-ruling.md`. In `euc_terrain`: `src/collider.rs`, `src/payload.rs`,
`src/foliage_removal.rs`. In `euc_physics`: `src/static_batch.rs`, `replace_statics_with_compounds` in
`src/world/bulk.rs`. In `euc_physics_format`: `StaticBatchData`, `ConvexHull`. TERR-03, TERR-10 and PHYS-56 in the build
specs. `euc_terrain_cook/tests/colliders.rs` and `tests/foliage_removal.rs`.

**Change.**

| File | What |
|---|---|
| `euc_terrain/src/prepare.rs` (new, feature `physics`) | `Slot`, `Batch`, `pool`, `free` and the spawn, moved out of `collider.rs` for the two that use them |
| `euc_terrain/src/collider.rs` | Uses it. `TerrainColliders::with_foliage` |
| `euc_terrain/src/foliage_collider.rs` (new, feature `physics`) | `FoliageShape`, `FoliageColliders`, `StreamedFoliage`, the cell's batch, taking parts out |
| `euc_terrain/src/payload.rs` | `FoliageKind` drives it. A staged list knows its data layer |
| `euc_terrain/src/foliage_removal.rs` | Both functions also take the parts out |
| `euc_terrain/src/types.rs`, `src/lib.rs` | `TerrainError::BadFoliageCollider(String)`, exports, the crate's text |
| `euc_terrain/tests/foliage_colliders.rs` (new) | Shapes, scales, hits |
| `euc_terrain_cook/tests/foliage_colliders.rs` (new) | Cells, layers, removal, saves, the forest, the measurement |
| `docs/guide/ground-3d.md` (new), `docs/guide/README.md` | How to stand on streamed ground, trees and rocks |

**API.**

```rust
// euc_terrain, feature `physics`

/// The solid part of one foliage type, at scale 1, in the instance's own frame: its foot at the origin, y up.
#[derive(Clone, Debug, PartialEq)]
pub enum FoliageShape {
    /// A capsule from the foot up to `height_m`. Its lower round end is under the ground.
    Trunk { radius_m: f32, height_m: f32 },
    /// A ball whose middle is `middle_m` above the foot.
    Ball { radius_m: f32, middle_m: f32 },
    /// A convex hull.
    Hull(Arc<ConvexHull>),
}
impl FoliageShape {
    /// The hull in a cooked `.mphys`. Refuses every other kind of shape.
    pub fn hull(mphys: &[u8]) -> Result<FoliageShape, TerrainError>;
}

/// Which foliage types are solid, and how. Fixed when the `"foliage"` kind is registered.
#[derive(Clone, Debug, Default)]
pub struct FoliageColliders { /* private */ }
impl FoliageColliders {
    pub fn new() -> FoliageColliders;
    /// Gives the type `id` (`FoliageType::id`) a shape. Refuses a shape that cannot be, and a type that has one.
    pub fn with_shape(self, id: u16, shape: FoliageShape, material: PhysicsMaterialId)
        -> Result<Self, TerrainError>;
    /// The collision layer of all of them: 0 unless set.
    #[must_use]
    pub fn on_layer(self, layer: CollisionLayer) -> Self;
    /// The `user_tag` of every hit on them: 0 unless set.
    #[must_use]
    pub fn with_user_tag(self, tag: u32) -> Self;
    /// Holds the shapes against the world's types: see step 3.
    pub fn check(&self, types: &[FoliageType]) -> Result<(), TerrainError>;
}

impl TerrainColliders {
    /// Trees and rocks too. `register_payload_kinds_with_colliders` hands them to the `"foliage"` kind.
    #[must_use]
    pub fn with_foliage(self, foliage: FoliageColliders) -> Self;
}
impl FoliageKind {
    /// For a game that registers the kinds one by one.
    #[must_use]
    pub fn with_colliders(self, grid: GridDesc, colliders: FoliageColliders) -> FoliageKind;
}

/// The resource that says which trees and rocks are in physics.
#[derive(Debug, Default)]
pub struct StreamedFoliage { /* private */ }
impl StreamedFoliage {
    pub fn cells(&self) -> impl Iterator<Item = CellId> + '_;     // ascending
    pub fn batch(&self, cell: CellId) -> Option<StaticBatchId>;
    /// The tree or rock that a query hit names by its `body` and `part`. `None` for anything else.
    pub fn instance_of(&self, body: BodyHandle, part: u32) -> Option<FoliageInstanceId>;
    pub fn memory_bytes(&self) -> usize;
    /// Batches and instances that did not go in, and parts that did not come out, each logged with why.
    pub fn refused(&self) -> u64;
}
```

**Steps.**

1. *Move, alone, as the first commit.* The job half of `collider.rs` into `prepare.rs`. The ground's tests pass
   unchanged, and its job keeps its name.
2. *Shapes.* `with_shape` refuses a size that is not finite or not above 0, a trunk no taller than its radius, a
   negative `middle_m`, and a hull that the format refuses. For the last, encode it and decode it with
   `CookedShapeRef::decode`; no check of its own.
3. *`check`.* Refuses, by the type's name: a `Persistent` type that is `Solid` and has no shape; a shape for a type that
   is `Soft`, `None`, `GroundCover` or not in the table; a hull that is over `MAX_HULL_HALF_EXTENT_M` at the top of the
   type's `scale_range`. It is the game's to call. The kind has no table, so it cannot.
4. *The cell's parts.* From the staged list, in its order: each instance whose type has a shape. The tick thread copies
   those instances and nothing else. Beside the batch keep each part's index in the list, ascending. A cell with none
   starts no job and has no batch, and needs no `PhysicsWorld`.
5. *The batch*, in the job. Origin: the cell's middle at height 0, which is what an instance's offset counts from. A
   part: `offset`, `rotation()`, the type's material, the layer and the tag. With `s = scale()`:
   - `Trunk`: a capsule of radius `r·s` with its straight part from the foot to `(height − r)·s`. So `half_height` is
     `(height − r)·s / 2`, and the middle is as far up the instance's own axis.
   - `Ball`: radius `radius·s`, its middle `middle·s` up the same axis.
   - `Hull`: each point times `s`, encoded once for each type and scale code in the cell.

   An instance whose hull is too large at its scale is left out, logged with its type and index, and counted. Then
   `prepare` with the region grid, or `prepare_at` the world's origin, as for the ground, and `destructible()`.
6. *Life of the cell*, as `TerrainTileKind` has it: a job that starts last in `on_loaded_staged`; `staged_ready`; in
   `on_activate` the list first, then the batch, then the removals; `on_deactivate`; `on_unloaded` cancels. A missing
   `PhysicsWorld` fails a cell that has parts, and says so. A batch that physics refuses is logged and counted, and the
   trees stay as they are today.
7. *Data layers.* Keep the layer beside the staged list, and copy what the tile kind does: a layer goes live with its
   own list only, one given up before that is dropped with its batch, and the heap charge is the resident list's again.
   A layer's list that did go live stays until the cell goes, as now.
8. *Removal.* In `remove_foliage` and `apply_foliage_removals`, note which indices the key names that are not removed
   yet, before `mark_removed`. Then take their parts out in **one** call to `replace_statics_with_compounds`, with no
   children. Find a part by binary search in step 4's list. An instance with no part is fine. If physics refuses, log it
   and count it; the removal stands.
9. *`instance_of`.* A map from the batch's body to its cell; then step 4's list. It answers for a removed instance too,
   since a hit may be a tick old.
10. *Docs*, below.

**Tests.** Seeded. *By hand*: make the change, see it fail, put it back, and say so in the PR.

| Test | Shows | Control |
|---|---|---|
| `a_trunk_stands_where_it_grows` | 200 trunks of random place, lean and scale. Level rays at half height, across each one's axis, hit at the radius times the scale, within 1 mm | *By hand*: leave out the scale; leave out the turn. Both fail |
| `a_trunk_has_its_height` | A ray down the axis hits at the height times the scale, within 1 mm. Nothing is hit just above. The foot's round end is under the origin | *By hand*: middle at half the height |
| `a_ball_and_a_hull_have_their_scale` | A ball, and a hull that is not the same on any two sides, at 5 scales and turned: 100 rays each, against the test's own ray and plane sums, within 1 mm | The hull turned the other way fails |
| `hulls_of_one_scale_are_shared` | 300 rocks in 4 scale codes put 4 shapes in the batch. Count on the data, before it is prepared | - |
| `shapes_that_cannot_be_are_refused` | Each refusal of steps 2 and 3, by the type's name | A right table passes |
| `a_hit_names_its_tree` | Rays, a ball's sweep and an overlap in a cell of 500, with bushes between so that part and index differ: the right `FoliageInstanceId`. A hit on the ground, and on a loose body, gives `None` | *By hand*: return the part as the index |
| `trees_come_and_go_with_their_cell` | With 0 and 2 workers: no hit before the cell is `Active`, a hit in the tick it is, none after. The physics state hash is then the one from before. Equal hits in both runs | - |
| `a_felled_tree_is_out_in_the_same_tick` | Hit, `instance_of`, `removal`, `remove_foliage`: the same ray goes through at once, and hits the tree behind. The neighbours stay. A ball that leans on the tree falls. Same with 40 felled in one tick | The tree that was not felled still stops the ray |
| `a_felled_tree_is_out_when_its_cell_loads_again`, `..._and_from_a_save` | Out in the tick the cell is `Active`, and so after a re-cook that renumbers the list | *By hand*: no taking out in `apply_foliage_removals` |
| `who_joins_late_has_the_same_handles` | One world fells three trees live. Another loads the cell with the three recorded. Equal body, equal parts on 200 hits | *By hand*: prepare without the felled ones (D4) |
| `a_layers_trees_replace_the_base` | As the ground's test of layers: one batch after the switch, and none when the cell goes. A layer given up while its job waits leaves the base's | - |
| `a_cell_without_a_physics_world_fails` | It says why. A cell with bushes only loads. Without colliders all is as today | - |
| `unloading_while_the_job_waits_leaves_nothing` | As the ground's | - |
| `a_walker_and_a_car_stop_at_a_tree` | A character that walks at a trunk stays outside it, and slides past when it comes off the middle. A dynamic box at 20 m/s does not pass through | The same runs with no colliders go through |
| `the_forest_is_solid` | `forest_dense(3)`: every conifer, broadleaf and rock of the middle cell is hit from above. Bushes and ferns are not | - |

Fast things and thin trunks: if the box at 20 m/s goes through a trunk of 0.2 m, that is the step's limit and not this
package's. Say at which speed, and turn on continuous detection for the test's body.

**Bench.** No new row, no baseline changed. `bench_tile_activation` does not move. `measure_foliage_colliders` (ignored,
release, with `bench::exclusive()`) prints, for the middle cell of `forest_dense(3)` with a hull of 20 points for the
rocks:

| Figure | Tell me if over |
|---|---|
| Parts and distinct shapes in the cell | no limit; I expect 600 to 1,500 parts |
| The job: making and preparing the batch | 3 ms |
| The tick thread at load: the scan and the copy | 0.05 ms |
| The tick thread at activation: the insert | 0.1 ms |
| One tree felled; and a cell that loads with 100 felled ones | 0.1 ms; 1 ms |
| Memory of the batch | 2 MB |
| A step of 100 awake boxes on 25 such cells, with and without the trees and with no box near one | 10 % more |

These limits are my estimates, from 3 ms to prepare and 0.036 ms to insert 5,000 parts. Over one of them: send the
number before you make anything faster. The 100 felled ones may be slow in the search by key, which is there today. If
so, one pass over the list for all keys is in this package.

**Settings.** None. **Goldens.** None. If one moves, stop.

**Done when.**
- `cargo test -p euc_terrain -p euc_terrain_cook -p euc_physics -p euc_world_physics`.
- `cargo check -p euc_terrain`, and `cargo tree -p euc_terrain -e normal` shows no `rapier3d`.
- The measurement is in **Built**, and each control by hand failed as told.
- `cargo run -p xtask -- ci --affected --test-jobs 4`, and before it `check-code-pins` and `check-feature-tests`.

**Review.** The Decision Maker, with the table of figures. I will look at: that the tick thread does nothing that grows
with the parts but the copy; that the first commit only moves code; that no path marks an instance removed through these
two functions and leaves its part; and that the default build of `euc_terrain` names no physics.

**Not in it.** The tree that falls over: a body the game makes from the instance's place, turn and scale. Bushes that
slow. Crowns and branches. Trees in the navmesh (TERR-45). Trees past the active cells. The hull of a rock cooked from
its mesh by the engine. A `foliage.remove` tool. Traffic cars, which follow their lane and meet nothing.

**Limits to write down.**
- A type without a shape is not solid, and nothing says so at run time. Call `check` in a test or at start.
- Only a removal through `remove_foliage`, or one that is recorded when the cell loads, takes the collider out.
  `FoliageInstances::mark_removed` and `insert` change the list alone.
- A crash into a tree raises no `CollisionEvent`: those need an entity on both sides, as for all static batches.
- Characters on a navmesh do not know of trees, and walk up to them.
- All peers register the same shapes. The engine does not compare them.
- A full `PhysicsWorld::restore` to before a cell came, or before a tree fell, leaves the two out of step.
- A shape is as large as the game says. Nothing compares it with the drawn mesh.

**Spec.** Terrain-foliage: "Collision, nav and surface exports", the API sketch, the physics row of Integration points,
Task slicing.

---

# Changes elsewhere, in the same package

- **Module spec.** A "Built (tree and rock colliders, TERR-44, review)" paragraph after TERR-03's. Take "and trees and
  rocks have no colliders (TERR-44)" out of TERR-03's, and the same words out of "Still to do". In "Two tiers", ground
  cover stays without. One line that `Soft` has no effect yet.
- **`docs/guide/ground-3d.md`**, one page: the features to turn on; layers and their materials; shapes for trees and
  rocks; region size in whole cells; the axe, from a hit to `remove_foliage`; the limits. Its code is a doc test in
  `payload.rs` or `foliage_collider.rs`, so that it compiles. A row in the guide's README: "Stand on streamed 3D ground,
  and make its trees and rocks solid". Link it from `start-3d.md`, and from the `make-a-game` skill where that lists the
  pages.
- **`FoliageType::collision`**: its comment says that the game gives the shape, and names `FoliageColliders`.
- **`progress.md`**: the row of terrain.
- **New outline**, after TERR-44:

```markdown
### TERR-45 Trees and rocks in the navmesh

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | TERR-44, TERR-11 | todo |

**Scope.** Outline, filed by `reviews/next4-ruling.md`; expand before starting. A navmesh baked from terrain knows
nothing of trees, so a path leads through trunks. The bake leaves out what a solid instance stands on. To settle: where
the cook learns a type's radius (the terrain file's `canopies` are a pattern), and what a felled tree does to the mesh.
```

# Approvals

- **Protected files: none.** No `engine/layers.ron`: `euc_terrain` already has `euc_physics` and `euc_physics_format`
  behind `physics`. No baseline. No `engine/ci` row. If one turns out to be needed, stop and ask, with the row.
- **Crate edges, code pins, new crates, settings, goldens: none.** Do not keep a closure in a public type.
- **New public API as above. Approved.** The signature of `register_payload_kinds_with_colliders` stays.
- **`euc_physics` does not change.** If `body` and `part` turn out not to reach some hit, tell me which one.

# If it does not fit

- Leave out `Hull` first, with its two tests, and file it. Trunks and balls stand without it.
- Then the data layers' own list (step 7), but only if a layer's foliage is refused with colliders on, and not mixed.
- Never leave out removal (step 8), `instance_of` or the whole-list rule (D4).

# The next two

1. **POP-15, lane changes.** It ends cars that stand at the end of a lane for good, and opens POP-20. One warning for
   its text: a lane change starts and ends in the middle of a street, where POP-16 and POP-22 have no claim, so "no two
   cars touch" needs its own rule there.
2. **POP-17, parking.** If a game's characters get stuck on trunks before then, TERR-45 goes first.

BEH-12 (L) is worth an early start after these, since POP-14 waits for it and a player can drive through traffic until
then.

# What I did not check

- Nothing ran. All limits in the measurement are estimates, and so is the number of parts in a cell.
- That a player goes through trees today is from the code: nothing outside the cook, `forest.rs` and the agent surface
  reads `CollisionClass`, and `FoliageKind` names no physics. I did not see it in a game.
- I did not read how the contact step treats a thin capsule against a fast body; the test with the box is there to tell.
- I read PHYS-56 and PHYS-13a in the build spec and in `batches.rs`, not their tests. PHYS-56 is in review, not done.
- Whether a scaled hull always passes the decoder's check of canonical form. The encoder writes that form, so it should.
