# 3D navigation

`euc_nav_build` bakes a navmesh from the level, and `euc_nav` finds paths over it. The navmesh says
where someone of a given size can walk; moving them is still the pawn's job.
[`third_person.rs`](../../engine/crates/core/euc_client/examples/third_person.rs) has an enemy that
does this. For grids and 2D maps, see [Movement](movement.md#walk-to-a-point).

## Bake the navmesh

Bake from what the level collides with, so the two cannot disagree:

```rust
world.run_schedule();                       // physics holds the level after its first tick
let query = world.resource::<PhysicsWorld>().unwrap().query();
let source = PhysicsSource::new(&query, WorldPos::ORIGIN);
let input = NavInput::gather(&[&source], bounds);
let navmesh = bake_level(&input, WorldPos::ORIGIN, &AgentProfile::human(), &NavBuildConfig::default())?
    .into_mesh()?;
```

- Bake before you spawn anyone: every solid collider counts, and a pawn is one.
- `AgentProfile::human()` is 0.4 m in radius, 1.8 m tall and steps up 0.4 m. A bigger body needs its own
  profile, on its own layer, and its own bake.
- A big level bakes slowly, so bake it when you build the game: `NavMesh::save` writes a `.mnav` file and
  `NavMesh::load` reads it.
- With no physics world, describe the level to `NavGeometry` (`add_floor`, `add_box`) instead.

| Need | Use |
|---|---|
| Ground that costs more, or is out of bounds (mud, water) | An `AreaId` from `PhysicsSource::tag_areas`, then `QueryFilter::with_area_cost` or `excluding` |
| Ladders and jumps as part of a path | `PhysicsSource::ladder_tags`; `NavBuildConfig::auto_links` |
| Things that move and block the way (a parked cart, a shut door) | `TileCache`: `add_obstacle`, `move_obstacle`, `remove_obstacle`, then `update`. `Obstacle::Turned` for a cart at an angle |
| What stands still and may fall (trees, rocks, posts) | `NavInput::obstacles`, for every bake. No automatic link crosses them. In a `TileCache`, `baked_obstacle(i)` is the id to remove. For a forest, see [Keep characters off the trees](ground-3d.md#keep-characters-off-the-trees) |
| A world that streams in cells | `euc_nav_world` |

- Agents go round ground that costs more, except where the way over it costs less. At a cost of 5, one metre of mud is
  worth a way round of five.
- With `PhysicsSource`, a tree is solid in physics already: use either that or an obstacle, not both. Only an obstacle
  can fall.
- A tile of the default size takes 5 to 12 ms to build again, so give `TileCache::rebuild` jobs, or bake smaller tiles
  where much falls (NAV-31).

## Walk one enemy along a path

`find_path` returns a `PathCorridor`. Each tick, tell it where the pawn is and walk to its next corner:

```rust
let filter = QueryFilter::default();
if path.advance(&navmesh, feet, &filter) == CorridorEvent::Invalidated { /* plan again */ }
if let Some(corner) = path.corners(&navmesh, 1).first() {
    let to = corner.pos.relative_to(feet);
    // Yaw 0 looks along -Z and grows to the left.
    let intent = MoveIntent::forward_at((-to.x).atan2(-to.z));
    world.insert(enemy_controller, ControllerInput(intent))?;
}
```

The pawn stays in charge: it collides, climbs steps and falls, and the corridor follows it. Plan again a
few times a second while the goal moves, not every tick. `find_path` fails with `Unreachable` when there
is no way; `find_path_to` can instead return a path that ends as near as it can get.

Where the pawn stands in ground that costs more, its next corner can lie along the edge, and it walks along inside to
it. An agent of a `Crowd` steps out of the mud first; a pawn that you walk by its corners does not.

## Many at once

| Need | Use |
|---|---|
| Paths for many agents without a slow frame | `PathRequests`: ask, then poll. `update` spends a fixed amount of work each tick; use `PathRequests::deterministic()` in the simulation |
| Agents that step round each other | `Crowd`: `add_agent`, `set_target`, `update`, then steer each pawn by its agent's `desired_velocity` |
| A random place to wander to | `NavMesh::random_point` |
| Whether a straight walk is clear | `NavMesh::raycast` |

For a horde that chases one player, which shares one route map, see [Crowds and hordes](crowds.md). A
`Crowd` moves its own agents, and nothing joins them to pawns for you. Steer the pawn towards its
agent, and `Crowd::teleport` the agent back when the two drift more than about a metre apart (a pawn that
was pushed or got stuck). `set_target` with a new point plans a new path, so move the target only when the
goal has gone half a metre or so.

A crowd goes through any gap that the bake lets one agent through, one at a time where it is narrow. Nobody queues or
gives way, so wider doors are quicker: 200 agents need 100 s for one of 1.6 m, 40 s for 3 m and 23 s for 6 m.

## Give an enemy a mind

The example's enemy always knows where the player is. For one that has to see or hear them, use
`euc_behavior`: a brain (`.brain.ron`) decides, from what perception saw and heard, and cover and squad
helpers come with it. `euc_gameplay::BotsPlugin` runs brains on controllers of kind `Bot` or `NpcBrain`. A brain's
move goal is walked in a straight line, so for a level with walls give it the next corner of a path as its
goal, not the far end.

## Not built yet

- A plugin that walks pawns along the navmesh or joins a `Crowd` to them: the game writes the few lines
  above.
- Sidewalks for city pedestrians (NAV-09).
- Rebuilding the navmesh after destruction (NAV-10), and flying or swimming paths (NAV-11).
- Planned behaviour with smart objects (BEH-12).
