# Surfaces and pushes

How a 3D pawn (`euc_gameplay`, with `CharacterMovement`) is changed by what it stands on and in:
ice, mud, rivers, wind, bounce pads, low gravity and knockback. For a top-down walker see
[Movement](movement.md): its ground speeds are in `CellClass`.

You do not write a movement system for any of this. A world with none of it moves exactly as before.

| I want | Use |
|---|---|
| Slippery, slow or bouncy ground | `SurfaceMovement`, by the physics material's `SurfaceType` |
| A river, wind tunnel, moving walkway, low gravity, a bounce pad | `MovementVolume` on an entity with a sensor collider |
| Wind over the whole map, a river from the water system | `MovementPush::flow` on the pawn, set each tick |
| A blast or knockback | `MovementPush::impulse` on the pawn, set once |

## Ground

Physics already gives each material a `SurfaceType`. Say how pawns move on each:

```rust
use euc_gameplay::{SurfaceMovement, SurfaceResponse};

let mut surfaces = SurfaceMovement::new();
surfaces.set(ICE, SurfaceResponse { grip: Some(3.0), ..Default::default() })?;
surfaces.set(MUD, SurfaceResponse { speed: 0.5, jump: 0.6, ..Default::default() })?;
surfaces.set(RUBBER, SurfaceResponse { bounce: 0.7, ..Default::default() })?;
world.insert_resource(surfaces); // or SurfaceMovement::from_ron(text)
```

`grip` is the most the feet can change the pawn's velocity, in m/s²: about 15 for wet tiles and 3
for ice. A lower number takes longer to start, stop and turn, and a slide runs further.

## Places that carry, float or launch

Put a `MovementVolume` on an entity whose collider is a sensor:

```rust
use euc_gameplay::MovementVolume;

// A river: carries at 2 m/s along the entity's own x, and wading is slower. It acts in full
// once the feet are 1 m below the top.
let river = MovementVolume {
    flow: Vec3::new(2.0, 0.0, 0.0), speed: 0.6, full_depth_m: 1.0, ..Default::default()
};
let pad = MovementVolume { launch: Vec3::new(0.0, 12.0, 0.0), ..Default::default() };
let moon = MovementVolume { gravity: 0.2, ..Default::default() };
let updraft = MovementVolume { gravity: -0.5, drag: 1.0, ..Default::default() };
```

Turn the entity and the river turns with it. Where volumes overlap they combine. A volume with a
number movement cannot use is skipped, so call `validate()` on the ones you load.

## A river from the water itself

`MovementPush` is for what the game works out. The engine does not decide how strongly water or
wind moves your player; you do:

```rust
let mut flow = Vec3::ZERO;
if let Some(water) = water.sample(feet, tick) {
    if feet.0.y < water.surface_height_m {
        flow += water.flow_mps;
    }
}
flow += wind.sample(feet, 1.5, t_game_s).velocity_m_s * 0.1; // a light lean
// Insert a `MovementPush` once when the pawn spawns, then change only its flow, so an impulse
// set on the same tick is kept.
world.get_mut::<MovementPush>(pawn).unwrap().flow = flow;
```

A blast is one write: set `impulse` (m/s, added to the velocity). It is cleared once it is used.
Give a knockback or a sideways pad some up. A level push on the ground is braked by the feet
within centimetres.

## Online

Owners predict surfaces and volumes with nothing on the wire, as long as the server and every
client have the same `SurfaceMovement` and the same volumes. Treat them as level data. A volume
that only one side has shows up as constant corrections.

Set an impulse on the server; an impulse set on a client's own pawn is dropped.

A `flow` that changes with the tick or the place needs setting again for every tick the client
re-simulates. Do it on both sides in a prediction system added before gameplay's:

```rust
prediction.add_system("game.wind", |world, cx| {
    // For each `Predicted` pawn: work the flow out from `cx.tick` and its `NetPawn::feet()`,
    // and set it on the pawn's `MovementPush`.
});
gameplay_net.register(&mut prediction); // GameplayNetPlugin, after it
```

## Not built yet

Swimming and diving as modes of their own (GAME-69): deep water can float a pawn, with `gravity`
below 0 and some `drag`, but it does not swim. A pawn that is
carried plays its walk and makes footsteps, and a level throw does not carry (GAME-71). A pawn
cannot jump off a bouncy floor until it comes to rest. Slippery slopes do not pull a pawn down. Flow is
level only.
