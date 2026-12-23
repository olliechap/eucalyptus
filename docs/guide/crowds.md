# Crowds and hordes

`euc_nav::Crowd` walks many agents over a navmesh: it finds their way, keeps them from bumping into
each other and keeps them on the ground. This page is for 3D games with a baked navmesh; a 2D game on
a cell grid uses `GridPathFollower` ([Movement](movement.md)).

## Make a horde chase the player

Set every chaser's target to where the player is, as often as you like, and step the crowd once a
tick:

```rust
use euc_nav::{Crowd, CrowdAgentParams, CrowdConfig, MoveTarget, PathBudget, PathRequests};

let mut crowd = Crowd::new(CrowdConfig::from_settings(&nav_settings));
let mut requests = PathRequests::deterministic();
let budget = PathBudget::from_settings(&nav_settings, true);
let chaser = crowd.add_agent(&mesh, spawn, CrowdAgentParams::default())?;

// Each tick:
for id in &chasers {
    crowd.set_target(*id, MoveTarget::Point(player_pos))?;
}
crowd.assign_lods(&[camera_pos]);                       // cheaper avoidance far away
requests.update(&mesh, &budget);
crowd.update_with(&mesh, &mut requests, dt, Some(&jobs)); // None steps on this thread
for (id, agent) in crowd.agents() {
    // agent.position(), agent.desired_velocity(), agent.state()
}
```

From 32 agents heading for the same place, the crowd plans one shared route map (a flow field)
instead of a path each, and refreshes it as the player moves. There is nothing to turn on. Smaller
groups plan their own paths and keep them through small moves of the target. The result is the same
at any number of threads, so replays hold.

| I want to… | Use |
|---|---|
| Share a route map from fewer or more agents | `nav.flowfield_min_agents` |
| Let route maps reach further, or cap their work per tick | `nav.flowfield_max_cost_m`, `nav.flowfield_nodes_per_tick` |
| Surround the player instead of queuing on one spot | Chase the player's position until close, then give each agent its own `Point` or `Direct` place |
| Know who caught up | `CrowdEvent::Arrived` from `drain_events`; it is sent again only after the target has moved beyond `arrive_radius_m` |
| Play climbing, jumping and door animations | `CrowdEvent::LinkStarted` (`kind`, `anim_tag`) and `LinkFinished` |
| Send slow or heavy agents another way | A `QueryFilter` with its own area costs; agents share a map only with those whose filter is equal |
| Ask how far it is on foot to one place from many | `FlowField::build`, then `cost_from` |
| See what it is doing | `Crowd::flow_stats`, `CrowdAgent::follows_flow_field` |

Good to know:

- An agent that follows a shared map has no path of its own: `CrowdAgent::corridor` is `None`.
- When the player jumps or stands on something with no navmesh, the horde heads for where they left
  the ground, and nobody arrives until they are back.
- Agents share a map when their targets are on the same navmesh polygon. Give a horde the player's
  position, not a different offset each.

## Not built yet

Hierarchical paths in crowds for very long routes (NAV-22), and sidewalks for city pedestrians
(NAV-09).
