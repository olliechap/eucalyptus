# Flying enemies

`euc_nav::FlightCrowd` flies many agents through a 3D level: bats, birds, drones, ghosts that respect
walls. It finds their way round and over things, holds them at a height, keeps them off each other,
and dives them at something when you say so. For enemies on foot, see [Crowds and hordes](crowds.md).

## Bake the space they fly in

Flyers use a `FlightVolume`, baked from the same collision as the navmesh:

```rust
use euc_nav_build::{bake_flight, FlightBuildConfig};

let config = FlightBuildConfig {
    clearance_m: 0.4,                 // the radius of your largest flyer
    headroom_m: 20.0,                 // how high above the level they may go
    ..FlightBuildConfig::from_settings(&nav_settings)
};
let volume = Arc::new(bake_flight(&nav_input, level_origin, &config)?);
```

A gap closes when it is narrower than about twice the clearance and a voxel together: 1.8 m with the
defaults. For tighter gaps lower `nav.flight_voxel_size_m`; it costs memory. If the level has one
huge ground plane, set `bounds` to the part you play in. Outside the volume is solid. A game made of
voxels can fill a `FlightVolumeBuilder` itself.

## Send them after the player

```rust
use euc_nav::{FlightConfig, FlightCrowd, FlightEvent, FlightTarget, FlyerParams};

let mut flyers = FlightCrowd::new(volume, FlightConfig::from_settings(&nav_settings));
let bat = flyers.add_agent(spawn, FlyerParams { max_speed_mps: 7.0, ..Default::default() })?;

// Each tick:
flyers.set_target(bat, FlightTarget::Above { point: player_pos, height_m: 4.0 })?;
flyers.update_with(dt, Some(&jobs));    // None steps on this thread
for (id, flyer) in flyers.agents() {
    // flyer.position(), flyer.velocity(), flyer.state()
}
```

Set the target as often as you like. Under a low ceiling a flyer goes as high as it can. The result
is the same at any number of threads, so replays hold.

**Spread a flock out.** Give each flyer its own place round the player, a few metres apart and at
different heights. Twenty told to be at one point push at each other and never arrive.

## Swoop

```rust
use euc_nav::Swoop;

let swoop = Swoop { at: player_chest, speed_mps: 12.0, strike_m: 1.0 };
if flyers.swoop(bat, swoop) { /* play the screech */ }

// Each tick while it dives, to follow a player who runs:
flyers.aim_swoop(bat, player_chest);

for event in flyers.drain_events() {
    match event {
        FlightEvent::SwoopStruck { flyer, .. } => { /* damage is yours */ }
        FlightEvent::SwoopEnded { flyer, struck } => { /* back to flapping */ }
        _ => {}
    }
}
```

It dives straight, carries on past, climbs back to the height it began at and goes back to its
target. `swoop` returns `false` when a wall is in the way, so try again later. Others get out of a
diver's way.

- Aim at the player's chest, not their feet, and make `strike_m` at least the clearance and a voxel
  together. The centre of the flyer has to come that near.
- To let players dodge, stop calling `aim_swoop` a moment before it hits, or lower
  `max_accel_mps2`: a diver turns no harder than that allows.

| I want to… | Use |
|---|---|
| Hover on the spot, or hold still while others go round | `FlightTarget::None`, `FlightTarget::Stop` |
| Go to an exact point | `FlightTarget::Point`; one on the floor or a wall is moved to where the flyer fits |
| Call off a dive | `cancel_swoop` |
| Know it got there, or cannot | `FlightEvent::Arrived`, `PathFailed` |
| Open a door or knock down a wall for them | Bake again and call `set_volume` |
| Make a boss that small ones avoid | A higher `avoidance_priority` |
| Let more flyers find their way per tick | `nav.flight_nodes_per_tick`; `FlightCrowd::stats` shows how many wait |
| Check a line of sight, or find a free place to spawn | `FlightVolume::line_of_sight`, `nearest_open` |

Good to know:

- Flyers that can see where they are going search for nothing. The rest take turns, so with many
  behind walls some hover for a moment first.
- All flyers in one crowd share one volume. For a dragon and a bat, bake a volume and make a crowd
  each; the two crowds do not avoid each other.
- `flyer.velocity()` is there to turn and bank the model by. The crowd does not limit how fast one
  turns on the spot.

## Not built yet

Landing and perching, avoiding enemies on foot, and flight volumes that stream with a large world
(NAV-11).
