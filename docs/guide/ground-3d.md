# Stand on streamed 3D ground

A large outdoor world is cut into cells, and the cells near the players are loaded. This page makes their ground,
trees and rocks solid: characters, vehicles, shots and rays meet them while the cell is active, on a server as on a
client. A small 3D level made of boxes needs none of it ([Start a 3D game](start-3d.md)).

Turn the feature on in the game's `Cargo.toml`:

```toml
euc_terrain = { git = "…", rev = "…", features = ["physics"] }
```

## The ground

Register the terrain's cell data with colliders, once, before the first cell loads:

```rust
let ground = TerrainColliders::from_layers(&layers, &physics_desc.materials)?;
register_payload_kinds_with_colliders(&mut activation, grid, ground)?;
```

| Need | Use |
|---|---|
| Grass, rock and asphalt that sound and grip differently | Give each `TerrainLayer` a `surface`, and each physics material the same one. `from_layers` pairs them, and names a layer that has no material |
| Two layers that sound alike and grip differently | `with_material` for the one |
| Which cells have ground now | The `StreamedGround` resource |
| Work off the thread that ticks | A `SimJobs` resource with workers. Without them, as in a browser, the cell's tick pays for it |

The `PhysicsWorld` must be in the world before a cell loads, or the cell fails and says so. If it has regions,
`physics.region_size_m` is a whole number of cells, counted from the world's corner.

## Trees and rocks

A cell's list says where each tree is, and of which type. The game says how a type is drawn, and what is solid of it.
Changing a shape cooks nothing again, but bake the navmesh again if characters walk one.

```rust
let trees = FoliageColliders::new()
    .with_shape(PINE, FoliageShape::Trunk { radius_m: 0.3, height_m: 9.0 }, wood)?
    .with_shape(PEBBLE, FoliageShape::Ball { radius_m: 0.5, middle_m: 0.2 }, stone)?
    .with_shape(BOULDER, FoliageShape::hull(&boulder_mphys)?, stone)?;
trees.check(&foliage_types)?;
let ground = ground.with_foliage(trees);        // before the call that registers
```

- Give sizes at scale 1, from the foot of the model upwards. Each instance has its own scale and turn, and its collider
  has them too.
- A trunk is enough for a tree: nothing meets its branches. Its round lower end is under the ground, so make
  `height_m` the height that a player can reach or drive into, or the whole trunk.
- A hull comes from a cooked `.mphys`, or write out a `ConvexHull`. At its largest scale it is at most 20 m across.
  Each different size of a hull in a cell takes about 0.05 ms to prepare, so give small rocks a `Ball`.
- **Call `check`** in a test or at the start. A solid type without a shape is one that players walk through, and nothing
  else tells you. It also refuses a shape for a bush: `CollisionClass::Soft` does not slow anybody yet.
- `on_layer` and `with_user_tag` set the collision layer and the tag of all of them.

## Keep characters off the trees

Whoever walks a navmesh knows of trees only if its bake does. `footprints` says what each solid instance blocks, from
the shapes above, and the bake cuts that out. Terrain and navigation do not know each other, so your cook has the few
lines between them. For one cell, `layout` being the world's `NavCellLayout`:

```rust
let agent = AgentProfile::human();
let who = FoliageNavAgent { step_m: agent.max_step_m, height_m: agent.height_m };
let origin = layout.cell_origin(cell);
// The bake reads a little past the cell's edges, so everything here is of the cell and its eight neighbours.
let mut floors = Vec::new();
let mut blocked: Vec<Obstacle> = Vec::new();
for from in cell_and_neighbours {
    let nav = terrain.nav_grid(from, &TerrainNavConfig::default())?;
    let areas = nav.quads.iter().map(|q| q.area().map_or(AreaId::NULL, |_| AreaId::WALKABLE)).collect();
    let corner = nav.origin.relative_to(origin);
    floors.push(HeightGrid::new(corner, nav.spacing_m, u32::from(nav.resolution), nav.heights, areas)?);

    let list = &lists[&from];                   // FoliageCellData::decode of its cooked list
    for print in trees.footprints(&grid, from, (0..).zip(&list.instances), &who) {
        let (center, height) = (print.base.relative_to(origin), print.height_m);
        blocked.push(match print.outline {
            FootprintOutline::Round { radius_m } => Obstacle::Cylinder { center, radius: radius_m, height },
            FootprintOutline::Box { half_x_m, half_z_m, yaw_rad } => {
                Obstacle::Turned { center, half_x: half_x_m, half_z: half_z_m, yaw_rad, height }
            }
        });
    }
}
let floors: Vec<&dyn NavGeometrySource> = floors.iter().map(|f| f as _).collect();
let mut input = NavInput::gather(&floors, layout.bake_bounds(config.border_m(&agent)));
input.obstacles = blocked;
let side = layout.tiles_per_cell();
let tiles = bake_block(&input, origin, layout.key_base(cell), (side, side), &agent, &config)?;
```

- `trees` is the `FoliageColliders` from above. `with_foliage` takes it, so clone it for this.
- What the agent steps over blocks nothing, and neither does a type without a shape. Another size of agent has another
  bake, with footprints of its own.
- Nobody walks on a boulder: a hull blocks the box around it, and so does a hill made of one. For a hill, use a mesh
  collider and `PhysicsSource`.
- **When one falls** in a level with a `TileCache`, take it out by its place in `input.obstacles`:
  `cache.baked_obstacle(place)` gives the id for `cache.remove_obstacle`; then `cache.update`. So set the obstacles after
  `gather`, as here, since `gather` leaves out what is outside its bounds; and keep the tree's cell and `print.index`
  for each place. `FoliageInstances::live(cell)` gives `footprints` what still stands in a running game.
- A data layer with trees of its own needs nav tiles of its own.

## Cut a tree down

Every hit has a `body` and a `part`, and these name the tree:

```rust
let hit = physics.query().raycast(&ray, &QueryFilter::default())?;
let id = world.resource::<StreamedFoliage>()?.instance_of(hit.body, hit.part)?;
let trees = world.resource::<FoliageInstances>()?;
let (tree, removal) = (*trees.instance(id)?, trees.removal(id)?);
remove_foliage(world, activation, removal).ok()?;
```

The tree is out of the list and out of physics when `remove_foliage` returns, and what leaned on it falls. With
persistence on (`Activation::enable_persistence`) it stays out when the cell loads again and from a save. The tree that
topples is the game's: make a body from `tree`'s offset, turn and scale. The whole of this is a tested example on
`StreamedFoliage` in the crate's docs.

**Online,** `remove_foliage` sends a `FoliageRemoved` event on the server. Send its bytes to the players, and call
`remove_foliage` with it there.

- A player whose game has not loaded that cell gets `FoliageRemoval::NotFound`, and nothing is recorded. Keep the event
  and apply it once the cell is active, or send the cell's removals with its delta. Otherwise the tree stands there.
- `remove_foliage` sends the event again on the receiving side. Do not pass that one on.

## Good to know

- Remove through `remove_foliage`. `FoliageInstances::mark_removed` and `insert` change what is drawn and leave the
  colliders as they were.
- A crash into a tree sends no `CollisionEvent`, since those need an entity on both sides. Cast a ray or a shape, or
  look at the vehicle's change of speed.
- In a world that streams, a felled tree leaves its hole in the navmesh: characters go round where it stood (NAV-29).
- Traffic cars follow their lanes and meet nothing. Keep trees off the road in the scatter rules.
- Give every player's game and the server the same shapes. The engine does not compare them.
- `PhysicsWorld::restore` of a whole world, from before a cell came or a tree fell, leaves the lists and the colliders
  out of step.
- A hit on a tree that is already gone still names it, for a tick-old hit. `FoliageInstances::is_removed` tells.
- `StreamedFoliage::refused` counts what did not go in or come out. It is 0 in a healthy game, and the log has why.

## Not built yet

- Streamed nav tiles that change while the game runs (NAV-29).
- Bushes that slow what goes through them.
