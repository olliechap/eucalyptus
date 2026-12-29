# TERR-45: trees and rocks in the navmesh (2026-12-29)

From the Decision Maker, delegated by the project owner. Read: `38558b5d` on `lights`. Nothing was built or run.

**Ruling: build TERR-45 from the text below, size M. Solid instances go into the bake as obstacles, the same kind that
a parked cart is today, and not as triangles. The bake learns them from `FoliageColliders`, the table that physics
has, so nothing is said twice. In a level with a `TileCache` a felled tree gives its ground back in the same package.
In a streamed world the hole stays until NAV-29, which I split off and file as an outline. No format, golden, setting,
crate edge, protected file or new crate changes. Step 1 is a measurement, and it can stop the work.**

## What I found (all by reading)

| | |
|---|---|
| F1 | `Obstacle` and `raster::carve` exist, in the `TileCache` only. An offline bake (`bake_level`, `bake_block`) takes triangles and axis boxes, and no obstacle |
| F2 | `TileCache` keeps each tile's grid from before the carving. So an obstacle that goes gives its ground back. Ground under baked *triangles* cannot come back: the grid never had it |
| F3 | A level baked with `PhysicsSource` while its trees are in physics has the holes today: `SceneQuery::triangles` gives capsules, balls and hulls. Nobody can fell those trees in the mesh (F2) |
| F4 | A tall hull baked as triangles leaves an island of floor inside itself. Its underside is below the ground, so the ground inside passes for floor when the top is over 1.8 m up |
| F5 | Shapes come from the game at run time, under the feature `physics`. The cooked list holds place, turn, scale and type. A type's radius is in no cooked file |
| F6 | `canopies` in the terrain file are for the shelter mask, which the cook makes itself. The engine has no command that cooks a world's nav tiles; the game joins terrain and nav, as `nav_export.rs` does |
| F7 | What PROC places goes through `FoliageScatter::with_placements` into the same list. It needs nothing of its own |
| F8 | `carve` looks at every cell of the tile for each obstacle, about 50,000. `rebuild` asks of every obstacle, for each dirty tile, which of all tiles it touches. Both are fine for ten carts and not for thousands of trees |
| F9 | The link pass checks its way against `Compact::solids`, which carving does not touch. A trunk's hole is about 1.3 m wide and `max_jump_gap_m` is 2.0, so with `jumps` on it would send characters through trunks |
| F10 | Nothing puts a removed instance back. "Grows back" has no API in terrain |
| F11 | `Crowd` takes its walls from the mesh (`walls_near`), and flow fields run over its polygons |

## Decisions

**D1. The bake learns shapes from `FoliageColliders`.** A new function there turns instances into footprints in plain
numbers: a circle or a turned box, a foot and a height. The caller copies them into the bake, as it does with
`TerrainNavGrid`. Not the terrain file: then a trunk would have two widths, and one of them would be wrong. It is
under `physics`, and that is right: without the feature no tree is solid, and nobody needs a hole.

The price: a trunk made thicker still cooks no terrain again, but the nav tiles must be baked again. The guide says so.

**D2. Obstacles, not triangles.** F2 and F4 decide it. An obstacle can go away again, leaves no island inside, and is
the smaller input. What we lose is the top of a boulder: nobody walks up there on the mesh. A horde whose target
stands on one gathers around it.

**D3. Three outlines.** A trunk and a ball are a cylinder. A leaning trunk is the circle around the part of it that is
below the agent's head. A hull is a box turned with the instance, so `Obstacle` gets a third variant, `Turned`. Parked
cars at an angle can use it too; `Box` is along the axes only.

**D4. What an agent steps over is no obstacle.** A rock whose top is no more than the agent's step above its foot is
left out. The caller gives the step and the height of the agent it bakes for.

**D5. No link goes through or over a tree or rock.** Baked obstacles count as solid without an upper end for the link
pass. Otherwise `climbs` would send a horde up a 3 m trunk and down the other side.

**D6. Felled, broken, grown back.**

| World | What happens |
|---|---|
| One level with a `TileCache` | `remove_obstacle` with the tree's id, and `update`. Grown back: `add_obstacle` with the same footprint. In this package |
| Streamed cells | The hole stays. Characters walk round a place where nothing stands any more. That looks odd for a moment and never walks anybody into something solid. NAV-29 ends it |
| A broken rock | As a felled tree. Its pieces are the game's: small ones need nothing, a large one is an obstacle |
| Grown back in a streamed world | Nothing to do: the baked tile is the world with every tree standing |

I do not put the rebuild of streamed tiles in here. It needs the cell's grid or its geometry again while the game
runs, on a job, and it must hold when a cell unloads and comes back. That is another M, and NAV-10 needs the same
thing.

**D7. Thick forests: measure first.** I do not know the polygon count. Three things already work for us. Holes that
overlap merge, so past a certain thickness the count falls again. Pockets under `min_region_area` go. A tile has
65,535 polygons to spend. The risk is in between: trunks about 2.5 m apart, which is what TERR-44's thick cell is.
Step 1 measures it, with limits below. If a limit is missed, stop and send me the figures. Do not tune the bake to
fit: `max_edge_error` also decides how near a wall people walk.

**D8. Crowds and bots need nothing beside the mesh** (F11). `MoveTarget::Direct` and a brain that walks in a straight
line ignore trees as they ignore walls. Two costs do follow the number of polygons: how far a flow field gets in one
tick, and how far ahead a follower sees, which is 8 polygons. The measurement has a crowd in it for that.

**D9. A game with its own baked tiles can leave them as they are.** Old `.mnav` and `"nav"` payloads load as before,
without holes. To get holes, see the table.

| The game bakes from | To have trees in it |
|---|---|
| Terrain grids | Add the footprints of the cell and its eight neighbours, and bake again |
| `PhysicsSource`, trees in physics | It has them. If trees can fall: leave their layer out with the source's `filter`, and pass footprints |
| `PhysicsSource`, before the trees come | Pass footprints, and bake again |
| A `NavInput` written out in full | It must add a line to compile, with or without trees: `obstacles: Vec::new()`, or `..Default::default()` |

## Approved, and not

| | |
|---|---|
| `NavInput::obstacles`, `NavGeometrySource::obstacles` (with a default), `Obstacle::Turned` | Approved. The first and third can break a game that names every field or matches every variant. Say so in the PR |
| Goldens | None may move. A bake without obstacles gives the same bytes. One that moves is a stop, not a new golden |
| `.mnav`, `MNVC`, `MTFL`, the terrain file | No change |
| Crate edges | None. `euc_terrain_cook` has both sides as dev-dependencies already |
| `opt-level` for `euc_nav_build` | Not approved. Keep the slow part in the ignored measurement |
| A radius on `FoliageType` or in the terrain file | No (D1) |
| A world nav cook command | Not here. It needs a crate edge and a ruling of its own |

---

# For the build spec

Replace the outline of TERR-45 in `docs/game-engine/build/world/terrain-foliage.md`:

```markdown
### TERR-45 Trees and rocks in the navmesh

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | TERR-44, TERR-11, NAV-05 | todo |

**Goal.** A path goes round trunks and boulders. The bake cuts out what a solid instance stands on, from the shapes
that physics has. In a level with a `TileCache`, a tree that falls gives its ground back.

**Read first.** `reviews/terr45-ruling.md`. In `euc_nav_build`: `src/raster.rs` (`carve`, `Compact`), `src/cache.rs`,
`src/source.rs`, `src/links.rs` (`blocked`, `climbs`), `voxelise` and `build_tile` in `src/lib.rs`. In `euc_terrain`:
`src/foliage_collider.rs`, `src/nav.rs`. `euc_terrain_cook/tests/nav_export.rs` and `tests/foliage_colliders.rs`.
`NavCellLayout::bake_bounds` in `euc_nav_world`.

**Change.**

| File | What |
|---|---|
| `euc_nav_build/src/lib.rs` | `Obstacle::Turned`, `NavInput::obstacles` and its check, carving in `bake_tile`, `bake_level` and `bake_block` |
| `euc_nav_build/src/source.rs` | `NavGeometrySource::obstacles`, for `NavInput` and for `Vec<Obstacle>`; `gather` collects them |
| `euc_nav_build/src/raster.rs` | `carve` walks only the columns that an obstacle covers, and knows `Turned` |
| `euc_nav_build/src/links.rs` | Baked obstacles block every link |
| `euc_nav_build/src/cache.rs` | Baked obstacles have ids; obstacles by tile |
| `euc_terrain/src/foliage_nav.rs` (new, feature `physics`) | `FoliageFootprint`, `FoliageColliders::footprints` |
| `euc_nav_build/tests/obstacles.rs` (new) | The bake, the links, the cache |
| `euc_terrain_cook/tests/foliage_nav.rs` (new) | Terrain, trees and nav together; two cells; the measurement |
| `docs/guide/ground-3d.md`, `docs/guide/navigation-3d.md` | See The rest |

**API.**

    // euc_nav_build

    pub enum Obstacle {
        Cylinder { .. },   // as it is
        Box { .. },        // as it is
        /// A box turned about up. `center` is the middle of its base. Its own x axis points along
        /// `(cos yaw, 0, -sin yaw)`, so a yaw of 0 is along the axes.
        Turned { center: Vec3, half_x: f32, half_z: f32, yaw_rad: f32, height: f32 },
    }

    pub struct NavInput {
        // ...
        /// What stands on the ground and is not ground: trees, rocks, posts. The bake cuts them
        /// out, grown by the agent's radius, and no automatic link crosses them.
        pub obstacles: Vec<Obstacle>,
    }

    pub trait NavGeometrySource {
        // ...
        /// Appends the obstacles that touch `bounds`. Sources without any add none.
        fn obstacles(&self, _bounds: Aabb, _out: &mut Vec<Obstacle>) {}
    }
    impl NavGeometrySource for Vec<Obstacle> { /* obstacles only */ }

    impl TileCache {
        /// The id of `NavInput::obstacles[index]`, to take it out when it falls. `None` past the
        /// input's end, or once it was removed.
        pub fn baked_obstacle(&self, index: usize) -> Option<ObstacleId>;
    }

    // euc_terrain, feature `physics`

    /// Who the footprints are for: the step and height of the agent that the bake is for.
    #[derive(Clone, Copy, Debug, PartialEq)]
    pub struct FoliageNavAgent { pub step_m: f32, pub height_m: f32 }

    /// What one solid instance blocks, for the navmesh builder.
    #[derive(Clone, Copy, Debug, PartialEq)]
    pub struct FoliageFootprint {
        /// The instance's place in its cell's list ([`FoliageInstanceId::index`]).
        pub index: u32,
        /// The middle of the outline, at the lowest point of the solid part.
        pub base: WorldPos,
        pub outline: FootprintOutline,
        /// From `base` to the top.
        pub height_m: f32,
    }

    #[derive(Clone, Copy, Debug, PartialEq)]
    pub enum FootprintOutline {
        Round { radius_m: f32 },
        /// Turned about up; its own x axis points along `(cos yaw, 0, -sin yaw)`.
        Box { half_x_m: f32, half_z_m: f32, yaw_rad: f32 },
    }

    impl FoliageColliders {
        /// What `trees` of `cell` block, in the order given. Types without a shape block nothing,
        /// and neither does what the agent steps over.
        pub fn footprints<'a>(
            &self,
            grid: &GridDesc,
            cell: CellId,
            trees: impl IntoIterator<Item = (u32, &'a FoliageInstance)>,
            agent: &FoliageNavAgent,
        ) -> Vec<FoliageFootprint>;
    }

`trees` fits both `(0..).zip(&data.instances)` in a cook and `FoliageInstances::live(cell)` in a running game.

**Steps.**

1. **The least that can be measured.** `NavInput::obstacles`, the carving in the three offline bakes, `carve` by
   columns, `footprints`, and `measure_trees_in_the_navmesh`. Send the figures. **If a limit under Measurement is
   missed, stop there.**
2. **Carving.** After `erode` and `mark_volumes`, per tile, the obstacles that reach the tile and its border.
   `voxelise` stays as it is and returns the grid from before. The offline bakes carve it and give no tile when
   nothing in the interior is left.
3. **`carve`.** From the obstacle's extent and the radius, the range of columns; then the same test as now on their
   cells. `Turned`: the distance from the cell's middle to the box is at most the radius, so its corners are round.
   `Cylinder` and `Box` keep their tests to the letter. Sines from `euc_math::det`.
4. **The check.** Every number is finite, and no size is below 0 (for `Box`, `max` is not below `min`). Else
   `NavError::BadGeometry` names the obstacle's index.
5. **Links.** Before the link pass, the columns under each baked obstacle, not grown, get a solid from its base with
   no upper end. Only the bake with `auto` does this. Obstacles that a game adds while it runs change no link, as
   today.
6. **`TileCache::build`.** The cache keeps the grid from before the carving, and builds the tile from a carved copy.
   Baked obstacles get the first ids, in the input's order. A tile that they cover whole stays in the cache and gives
   an empty tile, as a rebuild does today.
7. **Obstacles by tile.** A map from a tile to the ids that reach it, kept by add, remove and move. `rebuild` reads it
   and no longer walks all obstacles. `tiles_over` works out its range of tiles instead of asking each.
8. **`footprints`.** All sizes times the instance's scale, turned by its rotation, from the cell's middle at height 0:
   - *Trunk:* the axis from the foot, `height_m - radius_m` long, cut where it passes `agent.height_m` above the foot.
     The circle's middle is half way along that, seen from above. Its radius is the trunk's and half the length seen
     from above.
   - *Ball:* its middle and radius.
   - *Hull:* the box, along the instance's own x axis seen from above, that holds all points. If that axis is steeper
     than 80 degrees, its z axis.
   - The base is the lowest point of the solid part, the top is the highest.
   - Left out: no shape for the type; top at most `step_m` above the foot; base more than `height_m` above the foot.
9. **Tests, texts, the wider checks.**

**Tests.**

| Test | What must hold | By hand, must fail |
|---|---|---|
| `a_baked_cylinder_is_a_hole` | No mesh within the obstacle's radius. Walkable at the radius, the agent's and 0.35 m. A path across is longer than the straight line | Do not carve |
| `a_turned_box_blocks_what_it_covers` | 6 by 1 m at 30 degrees: closed along it, open 1.5 m beside its middle. The same at -30 degrees is another hole | Turn the other way |
| `carve_by_columns_is_carve_by_cells` | 500 random obstacles of the three kinds, some half outside: the same cells as the plain loop, which the test holds | One column too few |
| `the_same_bytes_without_obstacles` | `encode_tiles` of a test map before and after an empty list is gathered; no golden moves | - |
| `a_bad_obstacle_is_refused` | NaN, a radius below 0, `max` below `min`: `BadGeometry` with the index | Skip the check |
| `no_link_crosses_a_baked_obstacle` | Drops, jumps, mantles and climbs on, a row of 3 m trunks on flat ground: no automatic link. A real gap beside them has its jump | Leave out step 5 |
| `a_baked_obstacle_goes_and_comes_back` | `remove_obstacle(baked_obstacle(i))` and `update`: the ground is walkable. `add_obstacle` with the same: a hole again. The others stay | Keep the carved grid in the cache |
| `a_covered_tile_comes_back` | A box over a whole tile and its border: nothing to stand on. Removed: the tile is joined to its neighbours | Leave the tile out of the cache |
| `a_cache_and_a_bake_agree` | `TileCache::build` and `bake_level` with obstacles give the same tiles | Carve only one of them |
| `only_its_tiles_are_rebuilt` | 4,000 obstacles over 8 by 8 tiles, one removed: only the tiles it reaches are rebuilt. Moving one across a tile's edge too | Do not take the old tile's entry out |
| `footprints_hold_the_shapes` | Trunk, ball and hull at scales 0.4, 1 and 2, upright and leaning 20 degrees: points on the solid part, from the foot to the agent's height, are inside the outline | Leave out the scale; leave out the turn |
| `what_one_steps_over_is_left_out` | A ball whose top is 0.35 m up blocks nothing for a step of 0.4 and blocks for 0.3. Bushes block nothing | Leave out the rule |
| `a_path_goes_round_the_trees` | The forest's middle cell with its terrain, one tile of the thick cell: 200 paths, no point of any inside a solid part, none lost that exists without trees and does not end in a hole | Pass no footprints |
| `two_cells_agree_on_a_boulder` | A boulder on the edge of two cells, each baked with `bake_block` from its own corner with both lists: the hole is whole, a path passes it across the edge, and the edges of both tiles join | Give each cell only its own list |
| `a_felled_tree_opens_the_way` | A fence of trunks across a level: no path. `remove_foliage` for one, its id out of the cache: a path through the gap | Skip `update` |

Tests build at most one thick tile. The rest is in the measurement.

**Measurement.** `measure_trees_in_the_navmesh` in `euc_terrain_cook/tests/foliage_nav.rs`, ignored, `--release`,
alone. One cell of 128 m, tiles of 32 m, the default agent and config, the same ground each time:

| Cell | Solid |
|---|---|
| Empty | 0 |
| Forest | The middle cell of `forest_dense(3)`: 79 |
| Thick | TERR-44's `thick`, 1,500 |
| Thicker | The same, at 1.8 m by 1.8 m, as many as fit |

For each: tiles, polygons, vertices, split regions and dropped contours; bytes for the mean tile, the largest and the
cell; time of the bake per tile, and of the carving alone; time to take one tree out of a `TileCache` and update;
1,000 paths across: found, mean time, nodes; 200 agents of a `Crowd` with one target on the far side: time of a step,
ticks until the flow field covers all of them, ticks until 95 % arrive, and how many ever stood inside a solid part.

| Limit | Where from |
|---|---|
| Dropped contours: 0, everywhere | A dropped contour is floor that is missing |
| Forest: at most 40 KB for the mean tile and 0.6 MB for the cell | The navigation spec's row for a dense city |
| Thick and thicker: at most 120 KB for the mean tile and 2 MB for the cell | An estimate of the ruling's |
| Bake of a thick tile: at most 3 times the empty one | An estimate of the ruling's |
| Agents inside a solid part: 0 | |
| 95 % arrive in at most twice the ticks of the empty cell | An estimate of the ruling's |

The rest has no limit. Write all of it under **Built**. The time of a rebuild in the thick cell stands beside the
spec's row of 1 ms for one tile; a miss is recorded there, not repaired here.

**Settings.** None. The step and the height are the agent's.

**Goldens.** None new, none changed.

**The rest.**
- `docs/guide/ground-3d.md`: a section "Keep characters off the trees", with the join written out: footprints,
  `Obstacle`, `gather`, `bake_block`. The lists of the eight neighbours go in too. "Good to know" and "Not built yet"
  lose their lines on TERR-45 and get: a felled tree leaves its hole in a streamed world (NAV-29). "Changing a shape
  cooks nothing again" gets: but bake the navmesh again. A data layer with trees of its own needs nav tiles of its
  own.
- `docs/guide/navigation-3d.md`: a row for what stands still and may fall (`NavInput::obstacles`, `baked_obstacle`),
  and `Obstacle::Turned` for a cart at an angle. With `PhysicsSource`: either the trees in physics or footprints, not
  both, and only footprints can fall.
- Both module specs: Implementation status, and the terrain spec's list of what is missing. Both rows in `progress.md`.

**Limits.**
- Nobody walks on a boulder on the mesh. For one that is a hill, use a mesh collider and `PhysicsSource`.
- A hull blocks the box around it, at the width of its widest part.
- A path passes a trunk with about 0.1 m to spare at worst: the edge of a navmesh is that exact, at walls too.
- Automatic links do not change when a tree falls.
- One set of footprints for each agent, as with the bake.

**Not in it.** Streamed tiles while the game runs (NAV-29). Trees that grow back in `FoliageInstances`. Bushes that
cost more to walk through. A command that cooks a world's nav. Trees in flight volumes, traffic lanes or pavements.
New settings for the bake.

**Done when.** Every test holds and every control by hand has failed once; the measurement is in **Built** and inside
its limits; no golden moved; the texts are right; `cargo run -p xtask -- ci --affected --test-jobs 4` passes.

**Review.** To the Decision Maker, with the figures, the list of controls, and what is different from this text.

**If it grows past an M.** Steps 6 and 7 with their tests go to a package of their own. Then the offline bake has
trees, and `TileCache::build` refuses a `NavInput` with obstacles by name rather than leaving them out.
```

Add to `docs/game-engine/build/game-ai/navigation.md`, after NAV-28:

```markdown
### NAV-29 Streamed tiles rebuilt while the game runs

| Milestone | Size | Depends on | Status |
|---|---|---|---|
| P5 | M | NAV-07, TERR-45 | todo |

**Scope.** Outline, filed by `reviews/terr45-ruling.md`; expand before starting. A streamed cell's nav tiles are as
they were cooked, so where a tree fell or a rock broke the hole stays. Bake the tiles around a change again on a job,
from what stands now, and swap them into `StreamedNavMesh`. NAV-10 then only has to say what destruction changed. To
settle: whether a tile comes from a cooked grid (`.mnavc`) or from terrain, colliders and `FoliageInstances::live`
again; how a cell that comes back, or a save, gets its changes in; what a data layer's swap does to a rebuilt tile;
and the budget for one tick.
```

NAV-10 gets NAV-29 as a dependency beside NAV-05 and DEST-08.

## Order, and what to send back

1. TERR-45, step 1. Send the table of figures, also when every limit holds.
2. The rest of TERR-45, then the review.
3. POP-33 and POP-24, as ruled. NAV-29 waits until a game with streamed cells lets trees fall.

If `NavInput::obstacles` turns out to change a bake without obstacles in any byte, stop and tell me.

## Not checked

- Nothing ran. The polygon count, the bytes and the times of a thick forest are unknown; four of the limits are my
  estimates and may be wrong in either direction.
- I read `rebuild` as giving an empty tile when everything is carved away. I did not follow `build_tile` with an empty
  grid to its end; `a_covered_tile_comes_back` tests it.
- The 0.1 m to spare is a sum: 0.4 m of agent, less half a voxel's diagonal, less 1.3 voxels of edge error.
- The islands inside tall hulls (F4) are from reading the rasteriser. If they are real, levels baked from physics have
  them today; look once while you are there, and tell me.
- I did not look for games outside this repository that write out `NavInput` in full.
