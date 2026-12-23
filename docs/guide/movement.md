# Movement

This page is for 2D and isometric games. For 3D, see [3D characters](characters-3d.md) and
[3D navigation](navigation-3d.md).

Movement on the ground plane is `euc_gameplay_topdown` over `euc_tilemap`'s collision, in world
metres with x right and y down, stepped on the fixed tick. This is true for isometric games too:
the ground is still a plane, and only the drawing is projected.

## A body that walks

```rust
use euc_gameplay_topdown::{Dir8, Walker, WalkerParams};
use euc_tilemap::{CellClass, CellClasses, CellGrid, CollisionWorld};

let mut classes = CellClasses::new();
classes.set(OPEN, CellClass::OPEN).set(WALL, CellClass::SOLID);
let world = CollisionWorld::single(classes, 1.0, grid, WALL); // one chunk; outside reads as WALL
let mut walker = Walker::new(spawn, Dir8::S);
let params = WalkerParams { max_speed: 4.0, accel: 24.0, brake: 32.0, radius: 0.3 };
// Each tick, with the move action's value (y flipped to point down):
let moved = walker.step(&params, wish, dt, &world);   // slides along walls; `moved` says what it hit
```

| Need | Use |
|---|---|
| Slow ground, path cost | A `CellClass` with `speed` and `path_cost` |
| Sprint or slow by a factor | `Walker::step_scaled` |
| Stamina for sprint or dodge | `Stamina` |
| A drifting car | `ArcadeCar` |
| Props as solid boxes (fences, benches, placed things) | `CollisionWorld::add_blocker` and `remove_blocker` / `move_blocker` for one thing; do not rebuild the chunks |
| Blockers that come and go together (a region's props, a door) | `CollisionWorld::add_blocker_in` with a `BlockerScope` (`Chunk(key)` goes with `remove_chunk`, or `Group(n)`), then `remove_scope`, or `set_scope_enabled` to mask them |
| Raycasts, sight, "who is in this arc" | `CollisionWorld::raycast`, `line_of_sight`, `overlap_arc_visible`, `raycast_bodies` |
| A world of your own (not the tilemap) | Implement `TopDownWorld` (and `TopDownGrid` for paths) for it |
| Big or endless maps | `euc_tilemap::StreamedRegions::update` with a `load` callback (`RegionLoad::set_cells`, `add_blocker`, `contains` to skip props past the region's edge) and an `unload` callback, so collision and props come and go together ([Places](places.md)) |
| Standing on a deck or step | Draw the figure with `Draw::translated(Vec3::new(0.0, 0.0, height))`; the height you collide at stays the game's |

## Walk to a point

`GridPathFollower` plans a smoothed path over the grid round walls and blockers, steers along it,
slides off what it bumps and re-plans on a cadence (and early when pinned):

```rust
let mut follower = GridPathFollower::new(30);              // re-plan every 30 ticks
follower.plan(&world, walker.pos, goal, params.radius, 4096); // or plan_near for a blocked goal
// Each tick:
if follower.tick() { follower.plan(&world, walker.pos, goal, params.radius, 4096); }
let wish = follower.steer(walker.pos, 0.2, last_moved.as_ref());
last_moved = Some(walker.step(&params, wish, dt, &world));
```

Ask the follower whether the walk is over instead of checking for a zero wish:

```rust
let mut follower = GridPathFollower::new(30).with_give_up(90); // give up after 90 pinned steers
// Each tick, after steer:
match follower.status() {
    FollowStatus::Arrived => { /* the walk is done */ }
    FollowStatus::Stuck => { /* unreachable, or pinned too long: stop, say so */ }
    _ => {}
}
```

A goal inside a wall plans to the nearest cell it can enter (`plan_near` widens the ring). The
starter's `examples/tour.rs` does click to walk with this.
