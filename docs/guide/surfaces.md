# Surfaces and pushes

How a 3D pawn (`euc_gameplay`, with `CharacterMovement`) is changed by what it stands on and in:
ice, mud, rivers, wind, bounce pads, low gravity, knockback and water to swim in. For a top-down walker see
[Movement](movement.md): its ground speeds are in `CellClass`.

You do not write a movement system for any of this. A world with none of it moves exactly as before.

| I want | Use |
|---|---|
| Slippery, slow or bouncy ground | `SurfaceMovement`, by the physics material's `SurfaceType` |
| A river, wind tunnel, moving walkway, low gravity, a bounce pad | `MovementVolume` on an entity with a sensor collider |
| Wind over the whole map, a river from the water system | `MovementPush::flow` on the pawn, set each tick |
| Water to swim and dive in | `MovementVolume::swim`, or `MovementPush::water` for a sea |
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

The flow a query gives already goes round the rocks and piers you gave the river (`WaterWorld::set_rocks`, [water.md](water.md)).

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

A launch or an impulse carries the pawn for `carry_s` seconds (0.4 unless you say otherwise): until
then it brakes and steers with no more than `MovementParams::thrown_accel`. A level 6 m/s knockback
goes about 2 m. Raise `carry_s` for a longer flight, or set it to 0 for a pawn that keeps its feet.

A pawn standing in a river moves, but does not walk. `CharacterMovement::velocity` is how it moves
in the world and `own_velocity()` is what it does itself. The engine's animation parameters and
footsteps use the second; use it for your own too.

## Swimming

```rust
// A pool: deep parts are swum, shallow parts waded.
let pool = MovementVolume { swim: true, speed: 0.8, ..Default::default() };
```

The surface is the top of the collider's bounds. For a sea or a lake with waves, set the height
instead, each tick and beside the flow:

```rust
push.water = water.sample(feet, tick).map(|w| w.surface_height_m);
```

A pawn swims once the water covers `swim_depth` of its standing height (0.65), and floats with
`swim_float` of it under (0.75). At the surface it swims level. Crouch dives. Under water, forward
goes where the player looks, jump rises, crouch sinks, and doing nothing stays put. Jump at a bank
or a dock climbs out; steps and beaches need no key.

Animate with the `swimming`, `diving` and `water_depth` parameters. Online, a client has the modes of
every pawn but the depth of its own only. For drowning, give the pawn a
`Breath` and decide what running out does:

```rust
world.insert(pawn, Breath::full(20.0))?;
// Each tick, on the server:
if world.get::<Breath>(pawn).is_some_and(|b| b.is_out()) { /* damage, your way */ }
```

## Online

Owners predict surfaces and volumes with nothing on the wire, as long as the server and every
client have the same `SurfaceMovement` and the same volumes. Treat them as level data. A volume
that only one side has shows up as constant corrections.

Set an impulse on the server; an impulse set on a client's own pawn is dropped.

A `flow` or a `water` height that changes with the tick or the place needs setting again for every tick the client
re-simulates. Do it on both sides in a prediction system added before gameplay's:

```rust
prediction.add_system("game.wind", |world, cx| {
    // For each `Predicted` pawn: work the flow out from `cx.tick` and its `NetPawn::feet()`,
    // and set it on the pawn's `MovementPush`.
});
gameplay_net.register(&mut prediction); // GameplayNetPlugin, after it
```

## Not built yet

A diver does not fit where only a crouched pawn does, and swimming makes no noise bots hear. A pawn
cannot jump off a bouncy floor until it comes to rest. Slippery slopes do not pull a pawn down. Flow
is level only.
